//! 截图结果处理管线：快速预览先行展示、完整原图后台编码、会话状态推送
//!
//! 由 `commands::capture::start_capture` spawn 调用，与 command 层解耦。
//! 增量拼接已在截图循环内完成（见 `stitcher::StitchBuffer`），
//! 采集结束后只剩"裁剪 → 快速预览 → 完整原图编码"三步。

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use tauri::{AppHandle, Emitter, Manager};

use crate::error::{AppError, AppResult};
use crate::models::region::RegionConfig;
use crate::models::scroll_mode::ScrollMode;
use crate::models::session::{CaptureSession, SessionStatus};
use crate::models::setting::SettingsMap;
use crate::services::auto_capture::AutoCapture;
use crate::services::persistence::DbState;
use crate::services::shared::{
    emit_log, emit_status, flow_log, now_str, resolve_unique_path, thumbnail_file_name,
    PreviewReadyPayload,
};
use crate::services::stitcher;

/// 阶段2 编码产物：原图/缩略图落盘路径 + 原图保存失败时的 PNG 兜底字节流
struct EncodeOutcome {
    original_path_str: Option<String>,
    thumbnail_path_str: Option<String>,
    fallback_png: Option<Vec<u8>>,
}

/// 处理截图结果：预览先行推送，原图编码完成后再次推送并落会话
pub async fn handle_capture_result(
    app: AppHandle,
    auto_capture: Arc<AutoCapture>,
    session_id: i64,
    mut session: CaptureSession,
    region: RegionConfig,
    _scroll_mode: ScrollMode,
    settings: SettingsMap,
) {
    let result = auto_capture
        .auto_capture_grid(&region, &_scroll_mode, &settings)
        .await;

    if let Err(e) = result {
        emit_log(&app, "error", format!("截图失败: {} ({})", e.message, e.code));
        session.status = SessionStatus::Error.as_str().to_string();
        session.finished_at = Some(now_str());
        let db_state = app.state::<DbState>();
        finalize_session_failure(&app, &db_state, session_id, &session, &region.name);
        return;
    }

    // 增量拼接已在截图循环内完成，这里取走裁剪后的成品与瓷砖数
    let stitched_result = auto_capture.take_stitched().await;
    let Some((stitched, count)) = stitched_result else {
        flow_log(&app, "take_stitched 返回 None → 判定中断");
        emit_log(&app, "warn", "未捕获到截图（可能已被用户中断）");
        session.status = SessionStatus::Interrupted.as_str().to_string();
        session.finished_at = Some(now_str());
        let db_state = app.state::<DbState>();
        finalize_session_failure(&app, &db_state, session_id, &session, &region.name);
        return;
    };

    // 通知前端进入处理阶段（加载指示器）
    let _ = app.emit("capture:processing", count);

    let format = settings
        .get("output_format")
        .map(|s| s.to_uppercase())
        .unwrap_or_else(|| "JPG".to_string());
    let quality: u8 = settings
        .get("jpg_quality")
        .and_then(|s| s.parse().ok())
        .unwrap_or(95);
    let encode_format = format.clone();
    let region_name = region.name.clone();
    let app_for_task = app.clone();

    let encode_result = tokio::task::spawn_blocking(move || -> AppResult<EncodeOutcome> {
        // 历史缩略图（400px，Lanczos3 两段降采样）
        let thumb_bytes = stitcher::generate_thumbnail(&stitched, 400)?;

        // 完整原图编码 + 落盘
        let bytes = match encode_format.as_str() {
            "PNG" => stitcher::encode_png(&stitched, true)?,
            _ => stitcher::encode_jpeg(&stitched, quality)?,
        };

        let (original_path_str, thumbnail_path_str, fallback_png) =
            match app_for_task.path().app_data_dir() {
                Ok(ref dir) => {
                    let ts = chrono::Local::now().format("%Y%m%d_%H%M%S").to_string();
                    let pattern = settings
                        .get("filename_pattern")
                        .map(|s| s.as_str())
                        .unwrap_or("{region}_{timestamp}_{scrollMode}");
                    let filename = pattern
                        .replace("{prefix}", "stitched")
                        .replace("{timestamp}", &ts)
                        .replace("{region}", &region.name)
                        .replace("{scrollMode}", &region.scroll_mode);
                    let ext = if encode_format == "PNG" { "png" } else { "jpg" };
                    let original_folder = settings
                        .get("original_folder")
                        .filter(|s| !s.is_empty())
                        .map(PathBuf::from)
                        .unwrap_or_else(|| dir.join("originals"));
                    let _ = fs::create_dir_all(&original_folder);
                    let original_path =
                        resolve_unique_path(&original_folder.join(format!("{}.{}", filename, ext)));
                    match fs::write(&original_path, &bytes) {
                        Ok(_) => {
                            let thumbnail_folder = settings
                                .get("thumbnail_folder")
                                .filter(|s| !s.is_empty())
                                .map(PathBuf::from)
                                .unwrap_or_else(|| dir.join("thumbnails"));
                            let _ = fs::create_dir_all(&thumbnail_folder);
                            let thumb_stem = original_path
                                .file_stem()
                                .and_then(|s| s.to_str())
                                .unwrap_or(&filename);
                            let thumb_path =
                                thumbnail_folder.join(thumbnail_file_name(thumb_stem));
                            let thumb_str = match fs::write(&thumb_path, &thumb_bytes) {
                                Ok(_) => Some(thumb_path.to_string_lossy().to_string()),
                                Err(e) => {
                                    emit_log(&app_for_task, "warn", format!("保存缩略图失败: {}", e));
                                    None
                                }
                            };
                            (Some(original_path.to_string_lossy().to_string()), thumb_str, None)
                        }
                        Err(e) => {
                            emit_log(&app_for_task, "warn", format!("保存原图失败: {}", e));
                            (None, None, Some(bytes))
                        }
                    }
                }
                Err(ref e) => {
                    emit_log(&app_for_task, "warn", format!("获取 app_data_dir 失败: {}", e));
                    (None, None, Some(bytes))
                }
            };

        Ok(EncodeOutcome { original_path_str, thumbnail_path_str, fallback_png })
    })
    .await;

    let encode_result = match encode_result {
        Ok(r) => r,
        Err(e) => Err(AppError::new(
            format!("拼接任务执行失败: {}", e),
            "TASK_JOIN_ERROR",
        )),
    };

    match encode_result {
        Ok(outcome) => {
            // 完整原图就绪：更新预览路径并推送最终事件
            if let Some(p) = &outcome.original_path_str {
                auto_capture.set_preview_path(p.clone()).await;
            } else if let Some(png) = outcome.fallback_png {
                auto_capture.set_preview_png(png).await;
            }

            let final_path = outcome.original_path_str.clone();
            let _ = app.emit(
                "capture:preview-ready",
                PreviewReadyPayload { path: final_path },
            );
            emit_log(&app, "info", "完整原图已生成");

            session.status = SessionStatus::Completed.as_str().to_string();
            session.finished_at = Some(now_str());
            session.original_path = outcome.original_path_str.clone();
            session.thumbnail_path = outcome.thumbnail_path_str.clone();
            session.output_format = Some(format);
            session.jpg_quality = Some(quality as i32);
            let db_state = app.state::<DbState>();
            let _ = db_state.update_session(session_id, &session);
            emit_status(&app, false, count, count, &region_name);
        }
        Err(e) => {
            emit_log(
                &app,
                "error",
                format!("图像处理失败: {} ({})", e.message, e.code),
            );
            session.status = SessionStatus::Error.as_str().to_string();
            session.finished_at = Some(now_str());
            let db_state = app.state::<DbState>();
            finalize_session_failure(&app, &db_state, session_id, &session, &region_name);
        }
    }
}

/// 处理截图失败时的会话状态更新和事件推送
fn finalize_session_failure(
    app: &AppHandle,
    db_state: &DbState,
    session_id: i64,
    session: &CaptureSession,
    region_name: &str,
) {
    let _ = db_state.update_session(session_id, session);
    emit_status(app, false, 0, 0, region_name);
}
