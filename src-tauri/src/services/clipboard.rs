//! Windows 剪贴板写入：文本（CF_UNICODETEXT）与图片（CF_DIB）。

use crate::error::{AppError, AppResult};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GHND};
use windows::Win32::System::Ole::{CF_DIB, CF_UNICODETEXT};

/// 将文本写入系统剪贴板（Unicode）
pub fn copy_text(text: &str) -> AppResult<()> {
    let utf16: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let byte_len = utf16.len() * std::mem::size_of::<u16>();

    unsafe {
        let hmem = alloc(byte_len)?;
        let ptr = GlobalLock(hmem);
        if ptr.is_null() {
            let _ = GlobalFree(Some(hmem));
            return Err(AppError::new("锁定剪贴板内存失败", "CLIP_LOCK_FAILED"));
        }
        std::ptr::copy_nonoverlapping(utf16.as_ptr(), ptr as *mut u16, utf16.len());
        let _ = GlobalUnlock(hmem);

        set_clipboard_data(CF_UNICODETEXT.0 as u32, hmem)
    }
}

/// 将图片文件（解码后的位图）写入系统剪贴板（CF_DIB，32 位 BGRA，自底向上）
pub fn copy_image(path: &str) -> AppResult<()> {
    let img = image::open(path)
        .map_err(|e| AppError::new(format!("读取图片失败: {}", e), "IMAGE_OPEN_FAILED"))?;
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    if w == 0 || h == 0 {
        return Err(AppError::new("图片尺寸无效", "INVALID_IMAGE"));
    }

    // BITMAPINFOHEADER（40 字节）+ 像素数据（每像素 4 字节 BGRA）
    let header_size = 40usize;
    let mut dib = Vec::with_capacity(header_size + (w as usize) * (h as usize) * 4);
    dib.extend_from_slice(&(header_size as u32).to_le_bytes()); // biSize
    dib.extend_from_slice(&(w as i32).to_le_bytes()); // biWidth
    dib.extend_from_slice(&(h as i32).to_le_bytes()); // biHeight（正 = 自底向上）
    dib.extend_from_slice(&1u16.to_le_bytes()); // biPlanes
    dib.extend_from_slice(&32u16.to_le_bytes()); // biBitCount
    dib.extend_from_slice(&0u32.to_le_bytes()); // biCompression = BI_RGB
    dib.extend_from_slice(&(w * h * 4).to_le_bytes()); // biSizeImage
    dib.extend_from_slice(&0i32.to_le_bytes()); // biXPelsPerMeter
    dib.extend_from_slice(&0i32.to_le_bytes()); // biYPelsPerMeter
    dib.extend_from_slice(&0u32.to_le_bytes()); // biClrUsed
    dib.extend_from_slice(&0u32.to_le_bytes()); // biClrImportant
    // 像素：自底向上，BGRA 顺序
    for y in (0..h).rev() {
        for x in 0..w {
            let p = rgba.get_pixel(x, y).0;
            dib.extend_from_slice(&[p[2], p[1], p[0], p[3]]);
        }
    }

    unsafe {
        let hmem = alloc(dib.len())?;
        let ptr = GlobalLock(hmem);
        if ptr.is_null() {
            let _ = GlobalFree(Some(hmem));
            return Err(AppError::new("锁定剪贴板内存失败", "CLIP_LOCK_FAILED"));
        }
        std::ptr::copy_nonoverlapping(dib.as_ptr(), ptr as *mut u8, dib.len());
        let _ = GlobalUnlock(hmem);

        set_clipboard_data(CF_DIB.0 as u32, hmem)
    }
}

/// 分配可移动全局内存，返回无效句柄时转为错误
unsafe fn alloc(bytes: usize) -> AppResult<HGLOBAL> {
    let hmem = GlobalAlloc(GHND, bytes)
        .map_err(|e| AppError::new(format!("分配剪贴板内存失败: {}", e), "CLIP_ALLOC_FAILED"))?;
    if hmem.is_invalid() {
        return Err(AppError::new("分配剪贴板内存失败", "CLIP_ALLOC_FAILED"));
    }
    Ok(hmem)
}

/// 打开剪贴板并写入数据。成功时剪贴板接管内存所有权；失败时释放内存。
unsafe fn set_clipboard_data(format: u32, hmem: HGLOBAL) -> AppResult<()> {
    if let Err(e) = OpenClipboard(None) {
        let _ = GlobalFree(Some(hmem));
        return Err(AppError::new(format!("打开剪贴板失败: {}", e), "CLIP_OPEN_FAILED"));
    }
    let _ = EmptyClipboard();
    let set_result = SetClipboardData(format, Some(HANDLE(hmem.0)));
    let _ = CloseClipboard();

    if set_result.is_err() {
        let _ = GlobalFree(Some(hmem));
        return Err(AppError::new("写入剪贴板失败", "CLIP_SET_FAILED"));
    }
    Ok(())
}
