use std::fs;

use tauri::State;

use crate::error::{AppError, AppResult};
use crate::models::session::CaptureSession;
use crate::services::persistence::DbState;

/// 列出所有历史会话
#[tauri::command]
pub fn list_sessions(db: State<'_, DbState>) -> AppResult<Vec<CaptureSession>> {
    db.list_sessions()
}

/// 删除一条历史记录：
///   - 删除数据库记录
///   - 无条件删除该 session 的原图缩略图与截图缩略图文件
///   - delete_original=true 时删除该 session 的原图文件
///   - delete_screenshot=true 时删除该 session 的所有截图文件（exported_path 换行分隔）
#[tauri::command]
pub fn delete_session(
    db: State<'_, DbState>,
    session_id: i64,
    delete_original: bool,
    delete_screenshot: bool,
) -> AppResult<()> {
    let session = db
        .get_session(session_id)?
        .ok_or_else(|| AppError::new("会话不存在", "SESSION_NOT_FOUND"))?;

    if let Some(p) = session.thumbnail_path.as_ref().filter(|s| !s.is_empty()) {
        let _ = fs::remove_file(p);
    }

    // 截图缩略图（换行分隔）随记录无条件清理
    if let Some(paths) = session.screenshot_thumbnail_path.as_ref().filter(|s| !s.is_empty()) {
        for line in paths.lines() {
            let line = line.trim();
            if !line.is_empty() {
                let _ = fs::remove_file(line);
            }
        }
    }

    if delete_original {
        if let Some(p) = session.original_path.as_ref().filter(|s| !s.is_empty()) {
            let _ = fs::remove_file(p);
        }
    }

    // 截图路径可能多个（换行分隔）
    if delete_screenshot {
        if let Some(paths) = session.exported_path.as_ref().filter(|s| !s.is_empty()) {
            for line in paths.lines() {
                let line = line.trim();
                if !line.is_empty() {
                    let _ = fs::remove_file(line);
                }
            }
        }
    }

    db.delete_session(session_id)?;
    Ok(())
}

/// 删除历史记录中的单张截图：
///   - 删除截图文件及其对应缩略图
///   - 从 session 的 exported_path / screenshot_thumbnail_path 中移除对应项
#[tauri::command]
pub fn delete_screenshot(
    db: State<'_, DbState>,
    session_id: i64,
    screenshot_path: String,
) -> AppResult<()> {
    let session = db
        .get_session(session_id)?
        .ok_or_else(|| AppError::new("会话不存在", "SESSION_NOT_FOUND"))?;

    let target = screenshot_path.trim().to_string();
    let mut exported = split_lines(session.exported_path.as_deref());
    let mut thumbs = split_lines(session.screenshot_thumbnail_path.as_deref());

    let idx = exported
        .iter()
        .position(|p| p == &target)
        .ok_or_else(|| AppError::new("截图不存在于该记录", "SCREENSHOT_NOT_FOUND"))?;

    // 删除截图文件与其缩略图
    let _ = fs::remove_file(&target);
    if let Some(thumb) = thumbs.get(idx) {
        let _ = fs::remove_file(thumb);
    }

    exported.remove(idx);
    if idx < thumbs.len() {
        thumbs.remove(idx);
    }

    db.set_session_exported_paths(session_id, join_lines(&exported), join_lines(&thumbs))?;
    Ok(())
}

/// 将换行分隔的路径字符串拆分为非空路径列表
fn split_lines(raw: Option<&str>) -> Vec<String> {
    raw.unwrap_or("")
        .lines()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// 将路径列表拼接为换行分隔字符串，空列表返回 None
fn join_lines(lines: &[String]) -> Option<String> {
    if lines.is_empty() {
        None
    } else {
        Some(lines.join("\n"))
    }
}
