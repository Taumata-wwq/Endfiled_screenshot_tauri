use tauri::State;

use crate::error::AppResult;
use crate::models::region::RegionConfig;
use crate::models::scroll_mode::{clamp_capture_region, AllCountsResult, ScrollMode};
use crate::services::game_window::{self, VirtualViewport};
use crate::services::persistence::DbState;

/// 获取当前游戏窗口的 16:9 有效视口；窗口未打开或画面尺寸无效时返回 None
fn current_game_viewport() -> Option<VirtualViewport> {
    let info = game_window::find_endfield_window().ok()??;
    // 云游戏截图前会临时把画面调整为 16:9 且最大 1920×1080，界面推算应与该有效尺寸一致
    let rect = if info.is_cloud {
        let (width, height) = game_window::cloud_capture_target(&info.client_rect);
        game_window::ClientRect {
            left: info.client_rect.left,
            top: info.client_rect.top,
            width,
            height,
        }
    } else {
        info.client_rect
    };
    if rect.width <= 0 || rect.height <= 0 {
        return None;
    }
    Some(game_window::virtual_viewport(&rect))
}

/// 当前游戏窗口状态（用于前端尺寸检测提示与标题栏连接状态）
#[derive(serde::Serialize)]
pub struct GameWindowStatus {
    pub found: bool,
    pub title: String,
    pub page_title: String,
    pub browser_name: String,
    pub display_name: String,
    pub is_cloud: bool,
    pub width: i32,
    pub height: i32,
    pub too_small: bool,
    pub min_width: i32,
    pub min_height: i32,
}

#[tauri::command]
pub fn get_game_window_status() -> AppResult<GameWindowStatus> {
    let min_width = 1280;
    let min_height = 720;
    match game_window::find_endfield_window()? {
        Some(info) => {
            let rect = info.client_rect;
            let display_name = if info.is_cloud {
                format!("{}:{}", info.browser_name, info.page_title)
            } else {
                info.title.clone()
            };
            Ok(GameWindowStatus {
                found: true,
                title: info.title,
                page_title: info.page_title,
                browser_name: info.browser_name,
                display_name,
                is_cloud: info.is_cloud,
                width: rect.width,
                height: rect.height,
                too_small: rect.width < min_width || rect.height < min_height,
                min_width,
                min_height,
            })
        }
        None => Ok(GameWindowStatus {
            found: false,
            title: String::new(),
            page_title: String::new(),
            browser_name: String::new(),
            display_name: String::new(),
            is_cloud: false,
            width: 0,
            height: 0,
            too_small: false,
            min_width,
            min_height,
        }),
    }
}

/// 列出所有区域配置
#[tauri::command]
pub fn list_regions(db: State<'_, DbState>) -> AppResult<Vec<RegionConfig>> {
    db.list_regions()
}

/// 新增或更新区域配置（upsert）
#[tauri::command]
pub fn upsert_region(db: State<'_, DbState>, config: RegionConfig) -> AppResult<()> {
    db.upsert_region(&config)
}

/// 删除区域配置
#[tauri::command]
pub fn delete_region(
    db: State<'_, DbState>,
    name: String,
    aspect_ratio: String,
    scroll_mode: String,
) -> AppResult<()> {
    db.delete_region(&name, &aspect_ratio, &scroll_mode)
}

/// 列出所有滚动模式
#[tauri::command]
pub fn list_scroll_modes(db: State<'_, DbState>) -> AppResult<Vec<ScrollMode>> {
    db.list_scroll_modes()
}

/// 从 count=0 的 target 推导所有 0-8 次的数据
/// capture_region_x/y 可由前端显式传入（避免设置写入竞态），未传时读取持久化设置
#[tauri::command]
pub fn derive_all_counts(
    db: State<'_, DbState>,
    client_w: i32,
    client_h: i32,
    target_w: i32,
    target_h: i32,
    overlap_min: f64,
    capture_region_x: Option<f64>,
    capture_region_y: Option<f64>,
) -> AppResult<Option<AllCountsResult>> {
    let (default_x, default_y) = db.capture_region_settings();
    let capture_x = capture_region_x
        .map(|v| clamp_capture_region(v, default_x))
        .unwrap_or(default_x);
    let capture_y = capture_region_y
        .map(|v| clamp_capture_region(v, default_y))
        .unwrap_or(default_y);
    Ok(crate::models::scroll_mode::derive_all_counts_from_target(
        client_w, client_h, target_w, target_h, overlap_min,
        capture_x, capture_y,
    ))
}

/// 按当前游戏窗口的有效 16:9 视口推导 0-8 次参数，保证界面显示与实际拖拽/网格一致。
/// 未找到游戏窗口或窗口为 16:9 时，返回 1920×1080 参考推导结果。
#[tauri::command]
pub fn derive_effective_counts(
    db: State<'_, DbState>,
    target_w: i32,
    target_h: i32,
    overlap_min: f64,
    capture_region_x: Option<f64>,
    capture_region_y: Option<f64>,
) -> AppResult<Option<AllCountsResult>> {
    let (default_x, default_y) = db.capture_region_settings();
    let capture_x = capture_region_x
        .map(|v| clamp_capture_region(v, default_x))
        .unwrap_or(default_x);
    let capture_y = capture_region_y
        .map(|v| clamp_capture_region(v, default_y))
        .unwrap_or(default_y);
    if let Some(vp) = current_game_viewport() {
        if (vp.scale_x - 1.0).abs() > 0.0005 || (vp.scale_y - 1.0).abs() > 0.0005 {
            let client_w = (1920.0 * vp.scale_x).round().max(1.0) as i32;
            let client_h = (1080.0 * vp.scale_y).round().max(1.0) as i32;
            let counts = crate::models::scroll_mode::derive_all_counts_from_target(
                client_w, client_h, target_w, target_h,
                overlap_min, capture_x, capture_y,
            );
            let counts = counts.map(|all| {
                crate::services::auto_capture::adapt_counts_for_viewport(
                    all, overlap_min, &vp, capture_y,
                )
            });
            return Ok(counts);
        }
    }

    Ok(crate::models::scroll_mode::derive_all_counts_from_target(
        1920, 1080, target_w, target_h, overlap_min,
        capture_x, capture_y,
    ))
}

/// 从 0次记录的 target 推导指定次数的完整 RegionConfig
/// 大地图/自定义直接返回数据库值，不参与推导；基建区域按当前游戏窗口有效视口适配后返回
#[tauri::command]
pub fn derive_region_from_target(
    db: State<'_, DbState>,
    region_name: String,
    aspect_ratio: String,
    scroll_mode: String,
) -> AppResult<Option<RegionConfig>> {
    let region = db.derive_region_from_target(&region_name, &aspect_ratio, &scroll_mode)?;
    let Some(region) = region else {
        return Ok(None);
    };
    let Some(vp) = current_game_viewport() else {
        return Ok(Some(region));
    };
    let overlap_min = db
        .get_setting("overlap_min")?
        .and_then(|v| v.parse::<f64>().ok())
        .unwrap_or(0.0);
    Ok(Some(
        crate::services::auto_capture::adapt_region_for_viewport_params(
            &region, overlap_min, &vp,
        ),
    ))
}
