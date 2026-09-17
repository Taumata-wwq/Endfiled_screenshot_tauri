use crate::error::AppResult;
use crate::services::clipboard;

/// 将文本写入系统剪贴板
#[tauri::command]
pub fn copy_text_to_clipboard(text: String) -> AppResult<()> {
    clipboard::copy_text(&text)
}

/// 将图片文件内容写入系统剪贴板（位图）
#[tauri::command]
pub fn copy_image_to_clipboard(path: String) -> AppResult<()> {
    clipboard::copy_image(&path)
}
