//! 自动截图服务：蛇形遍历 + SendInput 中键拖拽 + BitBlt 截图
//!
//! 截图与拼接为双线并行：截图线程把瓷砖丢进通道即返回继续拖拽，
//! 合并线程独立消费贴入增量拼接缓冲，并按节流间隔渲染实时预览推送给前端。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};

use std::time::{Duration, Instant};

use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::{watch, Mutex};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::IsWindow;

use crate::error::{AppError, AppResult};
use crate::models::region::RegionConfig;
use crate::models::scroll_mode::ScrollMode;
use crate::models::setting::SettingsMap;
use crate::services::game_window::WindowInfo;
use crate::services::stitcher::StitchBuffer;
use crate::services::{emit_log, game_window, input, screenshot, shared};

#[derive(serde::Serialize, Clone)]
struct ProgressPayload {
    current: u32,
    total: u32,
    row: u32,
    col: u32,
}

pub struct AutoCapture {
    is_running: Arc<AtomicBool>,
    /// 拼接完成信号：合并线程结束时发送 Some((成品, 瓷砖数))；任务开始时重置为 None
    stitch_done_tx: watch::Sender<Option<(image::RgbaImage, u32)>>,
    stitch_done_rx: watch::Receiver<Option<(image::RgbaImage, u32)>>,
    preview_png: Mutex<Option<Vec<u8>>>,
    preview_path: Mutex<Option<String>>,
    app_handle: AppHandle,
}

impl AutoCapture {
    pub fn new(app_handle: AppHandle) -> Self {
        let (stitch_done_tx, stitch_done_rx) = watch::channel(None);
        Self {
            is_running: Arc::new(AtomicBool::new(false)),
            stitch_done_tx,
            stitch_done_rx,
            preview_png: Mutex::new(None),
            preview_path: Mutex::new(None),
            app_handle,
        }
    }

    pub fn is_running(&self) -> bool {
        self.is_running.load(Ordering::SeqCst)
    }

    /// 原子地开始一次任务：空闲时置位并返回 true，已有任务运行则返回 false。
    /// 避免命令层"检查-置位"之间的竞态导致并发双开截图任务。
    pub fn try_begin(&self) -> bool {
        self.is_running
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }

    /// 停止任务 / 释放运行占位。
    /// 语义说明：既用于用户中断截图，也用于命令层在启动前置校验失败时
    /// 复位 `try_begin` 占位，二者共享同一原子标志。
    pub fn stop(&self) {
        self.is_running.store(false, Ordering::SeqCst);
    }

    /// 等待合并线程完成并取走拼接结果（已裁剪到内容边界）与瓷砖数。
    ///
    /// 注意不能用"克隆后直接 changed()"：任务开始时的 `send_replace(None)`
    /// 已经顶过一次版本号，changed() 会立刻返回并把尚未提交的 None 当成结果。
    /// 这里用 borrow_and_update 循环消费版本，changed() 只会因合并线程的最终提交触发。
    pub async fn take_stitched(&self) -> Option<(image::RgbaImage, u32)> {
        let mut rx = self.stitch_done_rx.clone();
        loop {
            {
                let borrowed = rx.borrow_and_update();
                if let Some(result) = borrowed.as_ref() {
                    let value = result.clone();
                    drop(borrowed);
                    return Some(value);
                }
            }
            // 合并线程尚未提交：等待下一次版本变更（带兜底超时防悬挂）
            if tokio::time::timeout(Duration::from_secs(120), rx.changed())
                .await
                .is_err()
            {
                return None;
            }
        }
    }

    /// 存储拼接后的 PNG 字节流（供前端通过 `get_preview_image` 拉取）
    pub async fn set_preview_png(&self, bytes: Vec<u8>) {
        *self.preview_png.lock().await = Some(bytes);
    }

    /// 消费式取出预览图 PNG 字节流
    pub async fn take_preview_png(&self) -> Option<Vec<u8>> {
        self.preview_png.lock().await.take()
    }

    /// 存储拼接后预览图的磁盘路径（供 export_image 直接读取，避免前端传字节流）
    pub async fn set_preview_path(&self, path: String) {
        *self.preview_path.lock().await = Some(path);
    }

    /// 获取预览图磁盘路径（非消费式，导出裁剪图和原图都需要路径）
    pub async fn get_preview_path(&self) -> Option<String> {
        self.preview_path.lock().await.clone()
    }

    /// 蛇形遍历自动截图（拼接由独立合并线程并行处理）。
    pub async fn auto_capture_grid(
        &self,
        region: &RegionConfig,
        scroll_mode: &ScrollMode,
        settings: &SettingsMap,
    ) -> AppResult<()> {
        if region.grid_rows <= 0 || region.grid_cols <= 0 {
            let err = AppError::new(
                format!("网格行列数必须大于 0（收到 {}x{}）", region.grid_rows, region.grid_cols),
                "INVALID_GRID",
            );
            emit_log(&self.app_handle, "error", err.message.clone());
            // is_running 由命令层 try_begin 置位，所有退出路径都必须复位
            self.is_running.store(false, Ordering::SeqCst);
            return Err(err);
        }

        let total = (region.grid_rows as u32) * (region.grid_cols as u32);

        // 采集任务级清理：任务开始先清除可能残留的中键状态，任何结束路径（成功/报错/panic）都松开中键
        struct MouseCleanupGuard;
        impl Drop for MouseCleanupGuard {
            fn drop(&mut self) {
                input::release_middle_button();
            }
        }
        input::release_middle_button();
        let _mouse_cleanup = MouseCleanupGuard;

        self.is_running.store(true, Ordering::SeqCst);
        let _ = self.stitch_done_tx.send_replace(None);

        emit_log(&self.app_handle, "info", "开始自动截图...");
        shared::emit_status(&self.app_handle, true, 0, total, &region.name);
        shared::flow_log(&self.app_handle, format!("=== 任务开始 grid={}x{} total={} ===", region.grid_rows, region.grid_cols, total));

        // 截图前最小化主窗口，避免它抢焦点导致鼠标拖拽事件被 webview 接收而非到达游戏
        let minimize_on_capture = settings
            .get("minimize_on_capture")
            .map(|v| v == "true")
            .unwrap_or(false);
        // 截图结束后把本软件窗口弹到最前并聚焦
        let focus_after_capture = settings
            .get("focus_after_capture")
            .map(|v| v != "false")
            .unwrap_or(true);
        let main_window = self.app_handle.get_webview_window("main");
        let was_maximized = main_window.as_ref().and_then(|w| w.is_maximized().ok()).unwrap_or(false);
        if minimize_on_capture {
            if let Some(window) = &main_window {
                let _ = window.minimize();
                emit_log(&self.app_handle, "info", "已最小化主窗口，让出焦点给游戏");
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }

        let app_handle = self.app_handle.clone();
        let is_running = self.is_running.clone();
        let region_c = region.clone();
        let scroll_mode_c = scroll_mode.clone();
        let settings_c = settings.clone();

        // 合并线程：独立消费瓷砖通道，拼接完全与截图并行（允许落后于截图进度）
        let (tile_tx, tile_rx) = mpsc::channel::<(u32, u32, image::RgbaImage)>();
        let merger = MergerInput {
            app: app_handle.clone(),
            done_tx: self.stitch_done_tx.clone(),
            region: region_c.clone(),
            rx: tile_rx,
        };
        std::thread::Builder::new()
            .name("stitch-merger".into())
            .spawn(move || merger_loop(merger))
            .map_err(|e| AppError::new(format!("拼接线程启动失败: {}", e), "THREAD_SPAWN_ERROR"))?;
        shared::flow_log(&self.app_handle, "合并线程已启动");

        let join_result = tokio::task::spawn_blocking(
            move || -> AppResult<()> {
                let result = capture_grid_blocking(
                    &app_handle, &is_running, &region_c, &scroll_mode_c, &settings_c, &tile_tx,
                );
                // 无论成败都丢弃发送端，让合并线程排空通道并收尾
                drop(tile_tx);
                shared::flow_log(&app_handle, format!("截图线程结束 result={:?}", result.as_ref().map(|_| ())));
                result
            },
        )
        .await;
        shared::flow_log(&self.app_handle, "spawn_blocking 已返回");

        self.is_running.store(false, Ordering::SeqCst);

        if minimize_on_capture {
            if let Some(window) = &main_window {
                let _ = window.unminimize();
                if was_maximized {
                    let _ = window.maximize();
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
        if focus_after_capture {
            if let Some(window) = &main_window {
                let _ = window.show();
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
        }

        match join_result {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => {
                emit_log(&self.app_handle, "error", format!("截图失败: {} ({})", e.message, e.code));
                shared::emit_status(&self.app_handle, false, 0, total, &region.name);
                Err(e)
            }
            Err(e) => {
                let err = AppError::new(format!("截图任务执行失败: {}", e), "TASK_JOIN_ERROR");
                emit_log(&self.app_handle, "error", err.message.clone());
                shared::emit_status(&self.app_handle, false, 0, total, &region.name);
                Err(err)
            }
        }
    }
}

/// 合并线程的输入包
struct MergerInput {
    app: AppHandle,
    done_tx: watch::Sender<Option<(image::RgbaImage, u32)>>,
    region: RegionConfig,
    rx: mpsc::Receiver<(u32, u32, image::RgbaImage)>,
}

/// 合并线程主循环：消费瓷砖 → 增量贴入 → 节流推送实时预览；通道关闭后收尾。
/// 完全独立于截图线程运行，落后于截图进度是预期行为。
fn merger_loop(input: MergerInput) {
    let MergerInput { app, done_tx, region, rx } = input;
    let mut sb: Option<StitchBuffer> = None;
    let mut last_emit = Instant::now() - Duration::from_secs(1);
    let mut prev_frame: Option<String> = None;
    // 清理上一次任务遗留的实时帧（最后一帧保留到此时，避免 webview 加载中被删）
    clean_stale_live_frames(&app);
    shared::flow_log(&app, "合并线程启动，等待瓷砖...");

    for (row, col, img) in rx {
        if sb.is_none() {
            shared::flow_log(&app, format!("合并线程收到首张 tile={}x{} grid={}x{}", img.width(), img.height(), region.grid_rows, region.grid_cols));
            match StitchBuffer::new(
                (img.width(), img.height()),
                (region.grid_rows.max(0) as u32, region.grid_cols.max(0) as u32),
                (region.overlap_x, region.overlap_y),
            ) {
                Ok(b) => sb = Some(b),
                Err(e) => {
                    emit_log(&app, "error", format!("拼接缓冲创建失败: {}", e.message));
                    break;
                }
            }
        }
        let Some(buffer) = sb.as_mut() else { break };
        buffer.paste(row, col, &img);

        // 实时预览节流推送：每帧独立文件名（避免查询参数与半写读竞态），写后删除上一帧
        if last_emit.elapsed() >= Duration::from_millis(600) {
            let done = buffer.count();
            if let Some(bytes) = buffer.render_preview(1280) {
                if let Some(path) = write_live_preview(&app, &bytes, done) {
                    if let Some(old) = prev_frame.replace(path.clone()) {
                        let _ = std::fs::remove_file(&old);
                    }
                    let _ = app.emit("capture:live", shared::LivePreviewPayload { path });
                }
                last_emit = Instant::now();
            }
        }
    }

    // 通道关闭（截图线程结束）：裁剪成品并通知等待方。
    // 最后一帧实时文件保留不删——webview 可能仍在加载它；过期帧由下次任务启动时清理
    shared::flow_log(&app, format!("通道关闭，贴入瓷砖数={}", sb.as_ref().map(|s| s.count()).unwrap_or(0)));
    let result = sb.map(|s| {
        let count = s.count();
        (s.finalize(), count)
    });
    shared::flow_log(&app, format!("提交拼接结果: {}", match &result {
        Some((_, count)) => format!("Some({count}张)"),
        None => "None".into(),
    }));
    let _ = done_tx.send(result);
}

/// 实时预览帧目录：位于系统缓存目录，避免在 app_data_dir 下残留 previews 文件夹
fn live_preview_dir(app: &AppHandle) -> Option<std::path::PathBuf> {
    let dir = app.path().app_cache_dir().ok()?.join("live-preview");
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

/// 写入实时预览帧（带帧序号的独立文件名，webview 加载无需防缓存参数）
fn write_live_preview(app: &AppHandle, bytes: &[u8], frame: u32) -> Option<String> {
    let dir = live_preview_dir(app)?;
    let path = dir.join(format!("live_{frame}.jpg"));
    std::fs::write(&path, bytes).ok()?;
    Some(path.to_string_lossy().to_string())
}

/// 清理上一次任务遗留的实时预览帧，并移除旧版本遗留的 app_data_dir/previews 目录
fn clean_stale_live_frames(app: &AppHandle) {
    if let Some(dir) = live_preview_dir(app) {
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                if name.to_string_lossy().starts_with("live_") {
                    let _ = std::fs::remove_file(entry.path());
                }
            }
        }
    }
    // 旧版本把实时预览帧写在 app_data_dir/previews，迁移后不再使用，直接删除整个目录
    if let Ok(data_dir) = app.path().app_data_dir() {
        let _ = std::fs::remove_dir_all(data_dir.join("previews"));
    }
}

// 同步核心流程

/// 截图配置：由 `read_capture_settings` 从 settings + region 读取，避免子函数重复读取。
struct CaptureSettings {
    stabilize_delay: f64,
    screenshot_delay: f64,
    drag_duration: f64,
    drag_margin_bottom: i32,
    drag_margin_left: i32,
    capture_region_x: f64,
    capture_region_y: f64,
    capture_offset_y: f64,
}

/// 准备截图阶段的中间结果
struct PrepareResult {
    window_info: WindowInfo,
    settings: CaptureSettings,
}

/// 同步执行完整截图流程：准备 → 检查运行状态 → 蛇形遍历（瓷砖经通道交给合并线程）
fn capture_grid_blocking(
    app_handle: &AppHandle,
    is_running: &Arc<AtomicBool>,
    region: &RegionConfig,
    scroll_mode: &ScrollMode,
    settings: &SettingsMap,
    tile_tx: &mpsc::Sender<(u32, u32, image::RgbaImage)>,
) -> AppResult<()> {
    let prep = match validate_and_prepare_capture(app_handle, is_running, region, scroll_mode, settings)? {
        Some(p) => p,
        None => {
            emit_log(app_handle, "warn", "截图已被用户停止");
            return Ok(());
        }
    };
    run_serpentine_loop(app_handle, is_running, region, prep, tile_tx)
}

/// 准备截图：查找窗口、激活、读取设置、执行滚轮。返回 `None` 表示已被用户停止。
fn validate_and_prepare_capture(
    app_handle: &AppHandle,
    is_running: &Arc<AtomicBool>,
    region: &RegionConfig,
    scroll_mode: &ScrollMode,
    settings: &SettingsMap,
) -> AppResult<Option<PrepareResult>> {
    let window_info = match find_and_activate_window(app_handle, is_running)? {
        Some(w) => w,
        None => return Ok(None),
    };
    let capture_settings = read_capture_settings(settings, region);
    match do_scroll_blocking(
        app_handle, is_running, scroll_mode.scroll_count, window_info.hwnd,
        capture_settings.drag_margin_bottom, capture_settings.drag_margin_left,
    )? {
        Some(()) => {}
        None => return Ok(None),
    }
    Ok(Some(PrepareResult { window_info, settings: capture_settings }))
}

/// 查找并激活窗口。返回 `None` 表示已被用户停止。
/// activate_window 内部使用 CACHED_HWND，需先 find_endfield_window 填充缓存。
fn find_and_activate_window(
    app_handle: &AppHandle,
    is_running: &Arc<AtomicBool>,
) -> AppResult<Option<WindowInfo>> {
    let window_info = game_window::find_endfield_window()
        .map_err(|e| map_err_with_log(app_handle, e, "WINDOW_FIND_FAILED", "查找窗口失败"))?
        .ok_or_else(|| AppError::new("未找到终末地窗口，请先打开游戏", "WINDOW_NOT_FOUND"))?;
    emit_log(app_handle, "info", format!("找到窗口：{}", window_info.title));
    game_window::activate_window()
        .map_err(|e| map_err_with_log(app_handle, e, "WINDOW_ACTIVATE_FAILED", "激活窗口失败"))?;
    if !is_running.load(Ordering::SeqCst) {
        emit_log(app_handle, "warn", "截图已被用户停止");
        return Ok(None);
    }
    Ok(Some(window_info))
}

/// 读取截图配置（带默认值兜底，兜底值与 models/setting.rs 种子默认一致）。
/// capture_region_x/y 从 region 配置读取而非全局 settings：不同缩放级别下视图移动倍率不同，drag≠step。
fn read_capture_settings(settings: &SettingsMap, region: &RegionConfig) -> CaptureSettings {
    CaptureSettings {
        stabilize_delay: get_f64(settings, "stabilize_delay", 0.09),
        screenshot_delay: get_f64(settings, "screenshot_delay", 0.04),
        drag_duration: get_f64(settings, "drag_duration", 0.04),
        drag_margin_bottom: settings
            .get("drag_margin_bottom")
            .and_then(|v| v.parse::<i32>().ok())
            .unwrap_or(10),
        drag_margin_left: settings
            .get("drag_margin_left")
            .and_then(|v| v.parse::<i32>().ok())
            .unwrap_or(10),
        capture_region_x: region.capture_region_x,
        capture_region_y: region.capture_region_y,
        capture_offset_y: get_f64(settings, "capture_offset_y", 0.02),
    }
}

/// 执行滚轮 + 拖拽刷新。scroll_count <= 0 时跳过滚轮。返回 `None` 表示已被用户停止。
fn do_scroll_blocking(
    app_handle: &AppHandle,
    is_running: &Arc<AtomicBool>,
    scroll_count: i32,
    hwnd: isize,
    margin_bottom: i32,
    margin_left: i32,
) -> AppResult<Option<()>> {
    if scroll_count <= 0 {
        emit_log(app_handle, "info", "跳过滚轮滚动（scroll_count=0）");
        return Ok(Some(()));
    }
    emit_log(app_handle, "info", format!("执行滚轮滚动：向下滚动 {} 次", scroll_count));

    let client_rect = game_window::get_client_rect(hwnd)
        .map_err(|e| map_err_with_log(app_handle, e, "GET_CLIENT_RECT_FAILED", "获取客户区失败"))?;
    let center_x = client_rect.left + client_rect.width / 2;
    let center_y = client_rect.top + client_rect.height / 2;

    let is_running_clone = is_running.clone();
    input::do_scroll(scroll_count, center_x, center_y, || is_running_clone.load(Ordering::SeqCst));

    if !is_running.load(Ordering::SeqCst) {
        return Ok(None);
    }

    emit_log(app_handle, "info", "拖拽画面刷新...");
    input::refresh_view(client_rect.left, client_rect.top, margin_bottom, margin_left);
    emit_log(app_handle, "info", "滚轮滚动完成");
    Ok(Some(()))
}

/// 执行蛇形遍历截图（瓷砖经通道交给合并线程，本线程只管拖拽与截图）
fn run_serpentine_loop(
    app_handle: &AppHandle,
    is_running: &Arc<AtomicBool>,
    region: &RegionConfig,
    prep: PrepareResult,
    tile_tx: &mpsc::Sender<(u32, u32, image::RgbaImage)>,
) -> AppResult<()> {
    let rows = region.grid_rows as u32;
    let cols = region.grid_cols as u32;
    let total = rows * cols;
    let drag_distance = (region.drag_x, region.drag_y);
    let mut current: u32 = 0;

    emit_log(app_handle, "info",
        format!("开始蛇形遍历：{} 行 {} 列，共 {} 张", rows, cols, total));

    for row in 0..rows {
        if !is_running.load(Ordering::SeqCst) {
            break;
        }
        // 蛇形：偶数行左→右，奇数行右→左
        let is_even = row % 2 == 0;
        let col_indices: Vec<u32> = if is_even {
            (0..cols).collect()
        } else {
            (0..cols).rev().collect()
        };

        for (idx, &col) in col_indices.iter().enumerate() {
            if !is_running.load(Ordering::SeqCst) {
                break;
            }
            current = capture_one_cell(app_handle, &prep, tile_tx, row, col, current, total)?;
            // 行内移动（非最后一张）；move_camera 内部末尾已含 stabilize_delay
            if idx < col_indices.len() - 1 {
                move_camera_in_row(app_handle, &prep, is_even, drag_distance);
            }
        }

        if row < rows - 1 && is_running.load(Ordering::SeqCst) {
            emit_log(app_handle, "info",
                format!("下移：距离=({}, {}) 时长={:.3}s",
                    drag_distance.0, drag_distance.1, prep.settings.drag_duration));
            move_camera_blocking(
                app_handle, input::CameraDirection::Down, drag_distance, prep.window_info.hwnd,
                prep.settings.drag_margin_bottom, prep.settings.drag_margin_left,
                prep.settings.drag_duration, prep.settings.stabilize_delay,
            );
        }
    }

    emit_log(app_handle, "info",
        format!("采集完成，共 {}/{} 张已交由合并线程拼接", current, total));
    shared::flow_log(app_handle, format!("蛇形遍历结束: 发送 {}/{} 张, is_running={}", current, total, is_running.load(Ordering::SeqCst)));
    Ok(())
}

/// 截取当前格子：延迟 → 验证窗口 → 截图 → 交给合并线程 → emit 进度。
/// 返回更新后的 current。
fn capture_one_cell(
    app_handle: &AppHandle,
    prep: &PrepareResult,
    tile_tx: &mpsc::Sender<(u32, u32, image::RgbaImage)>,
    row: u32,
    col: u32,
    current: u32,
    total: u32,
) -> AppResult<u32> {
    std::thread::sleep(input::rand_delay(prep.settings.screenshot_delay));

    if !is_window_valid(prep.window_info.hwnd) {
        emit_log(app_handle, "error", "游戏窗口已关闭");
        return Err(AppError::new("游戏窗口已关闭", "WINDOW_CLOSED"));
    }

    let img = match screenshot::capture_center_region(
        prep.window_info.hwnd,
        prep.settings.capture_region_x,
        prep.settings.capture_region_y,
        prep.settings.capture_offset_y,
    ) {
        Ok(img) => img,
        Err(e) => {
            emit_log(app_handle, "error",
                format!("截图失败 (行{}列{}): {}", row + 1, col + 1, e.message));
            return Err(e);
        }
    };

    // 交给合并线程：无界通道，绝不阻塞截图节奏
    if let Err(e) = tile_tx.send((row, col, img)) {
        return Err(AppError::new(format!("拼接线程已退出: {}", e), "MERGER_GONE"));
    }

    let new_current = current + 1;

    emit_progress(app_handle, new_current, total, row, col);
    emit_log(app_handle, "info",
        format!("已截图 {}/{} (行{}列{})", new_current, total, row + 1, col + 1));

    Ok(new_current)
}

/// 行内移动相机到下一个格子（拖拽）。
fn move_camera_in_row(
    app_handle: &AppHandle,
    prep: &PrepareResult,
    is_even: bool,
    drag_distance: (i32, i32),
) {
    let direction = if is_even {
        input::CameraDirection::Right
    } else {
        input::CameraDirection::Left
    };
    emit_log(app_handle, "info",
        format!("拖拽方向={:?} 距离=({}, {}) 时长={:.3}s",
            direction, drag_distance.0, drag_distance.1, prep.settings.drag_duration));
    move_camera_blocking(
        app_handle, direction, drag_distance, prep.window_info.hwnd,
        prep.settings.drag_margin_bottom, prep.settings.drag_margin_left,
        prep.settings.drag_duration, prep.settings.stabilize_delay,
    );
}

/// 同步执行相机移动（SendInput + 中键拖拽）
#[allow(clippy::too_many_arguments)]
fn move_camera_blocking(
    app_handle: &AppHandle,
    direction: input::CameraDirection,
    drag_distance: (i32, i32),
    hwnd: isize,
    margin_bottom: i32,
    margin_left: i32,
    drag_duration: f64,
    stabilize_delay: f64,
) {
    let client_rect = match game_window::get_client_rect(hwnd) {
        Ok(r) => r,
        Err(e) => {
            // 获取客户区失败（窗口异常）时跳过本次移动并留痕，便于诊断错位截图
            emit_log(app_handle, "warn",
                format!("获取客户区失败，跳过 {:?} 移动: {}", direction, e.message));
            return;
        }
    };
    input::move_camera(
        direction, drag_distance, client_rect.left, client_rect.top,
        client_rect.width, client_rect.height,
        margin_bottom, margin_left, drag_duration, stabilize_delay,
    );
}

// 辅助函数

/// 构造带日志的错误：包装为 `AppError` 并 emit error 日志
fn map_err_with_log<E: std::fmt::Display>(
    app: &AppHandle,
    e: E,
    code: &str,
    msg: &str,
) -> AppError {
    let error_msg = format!("{}: {}", msg, e);
    emit_log(app, "error", error_msg.clone());
    AppError::new(error_msg, code)
}

fn is_window_valid(hwnd_raw: isize) -> bool {
    let hwnd = HWND(hwnd_raw as *mut _);
    unsafe { IsWindow(Some(hwnd)) }.as_bool()
}

/// 从 `SettingsMap` 读取 f64（解析失败返回 default）
fn get_f64(settings: &SettingsMap, key: &str, default: f64) -> f64 {
    settings.get(key).and_then(|v| v.parse::<f64>().ok()).unwrap_or(default)
}

/// emit 进度事件
fn emit_progress(app_handle: &AppHandle, current: u32, total: u32, row: u32, col: u32) {
    let payload = ProgressPayload { current, total, row, col };
    let _ = app_handle.emit("capture:progress", payload);
}
