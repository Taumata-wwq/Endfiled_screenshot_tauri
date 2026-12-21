use crate::error::{AppError, AppResult};
use std::sync::Mutex;
use windows::core::{BOOL, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, TreeScope_Descendants, UIA_DocumentControlTypeId,
    UIA_ImageControlTypeId,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    keybd_event, SetFocus, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, VK_MENU,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, EnumWindows, GetClientRect, GetForegroundWindow, GetWindowRect,
    GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow,
    IsWindowVisible, IsZoomed, SetForegroundWindow, SetWindowPos, ShowWindow, HWND_NOTOPMOST,
    HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW,
    SW_MAXIMIZE, SW_RESTORE, SW_SHOW,
};

/// 窗口信息（游戏窗口检测返回）
#[derive(Debug, Clone)]
pub struct WindowInfo {
    pub title: String,
    pub hwnd: isize,
    /// 游戏画面矩形（本地客户端为客户区；云游戏为浏览器页面内容区）
    pub client_rect: ClientRect,
    /// 是否来自浏览器云游戏
    pub is_cloud: bool,
    /// 云游戏所在浏览器名称（本地客户端为空）
    pub browser_name: String,
    /// 云游戏页面标题（从页面 Document 读取，缺失时回退窗口标题）
    pub page_title: String,
}

/// 客户区矩形（屏幕坐标）
#[derive(Debug, Clone, Copy)]
pub struct ClientRect {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

/// 有效 16:9 截图视口：非 16:9 窗口内居中的最大内接 16:9 矩形
#[derive(Debug, Clone, Copy)]
pub struct VirtualViewport {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
    /// 水平/垂直方向的投影缩放系数：1.0 表示无缩放；小于 1 时需按轴补偿拖拽与网格
    pub scale_x: f64,
    pub scale_y: f64,
    /// 有效视口高度占客户区高度的比例：用于计算实际子图在游戏投影下的垂直世界覆盖
    pub scale_by_height: f64,
}

/// 计算客户区内最大内接 16:9 视口（屏幕坐标，居中）。
/// 结合模式：水平方向取高度比例、垂直方向取宽度比例，纵向覆盖再按实际子图高度修正衔接。
pub fn virtual_viewport(client: &ClientRect) -> VirtualViewport {
    let w = client.width.max(1);
    let h = client.height.max(1);

    let fit_by_height_w = ((h as f64) * 16.0 / 9.0).round().max(1.0) as i32;
    let (vp_w, vp_h) = if fit_by_height_w <= w {
        // 宽屏/超宽屏：高度受限，取完整高度
        (fit_by_height_w, h)
    } else {
        // 窄高屏：宽度受限，取完整宽度
        let fit_by_width_h = ((w as f64) * 9.0 / 16.0).round().max(1.0) as i32;
        (w, fit_by_width_h.min(h))
    };

    let scale_by_height = (vp_h as f64 / h as f64).clamp(0.01, 1.0);
    let scale_by_width = (vp_w as f64 / w as f64).clamp(0.01, 1.0);

    VirtualViewport {
        left: client.left + (w - vp_w) / 2,
        top: client.top + (h - vp_h) / 2,
        width: vp_w,
        height: vp_h,
        scale_x: scale_by_height,
        scale_y: scale_by_width,
        scale_by_height,
    }
}

/// 缓存的游戏窗口句柄
static CACHED_HWND: Mutex<Option<isize>> = Mutex::new(None);

/// 获取窗口类名
fn get_window_class(hwnd: HWND) -> String {
    unsafe {
        let mut buffer = vec![0u16; 256];
        let len = windows::Win32::UI::WindowsAndMessaging::GetClassNameW(hwnd, &mut buffer);
        String::from_utf16_lossy(&buffer[..len as usize])
    }
}

/// 获取窗口所属进程名（不含扩展名）
fn get_process_name(pid: u32) -> String {
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let mut buffer = vec![0u16; 512];
        let mut size = buffer.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut size,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        if !ok || size == 0 {
            return String::new();
        }
        let path = String::from_utf16_lossy(&buffer[..size as usize]);
        std::path::Path::new(&path)
            .file_stem()
            .and_then(|v| v.to_str())
            .unwrap_or("")
            .to_ascii_lowercase()
    }
}

fn is_browser_process(name: &str) -> bool {
    matches!(
        name,
        "msedge" | "chrome" | "firefox" | "brave" | "opera" | "vivaldi"
            | "arc" | "360se" | "360chrome" | "qqbrowser"
    )
}

fn browser_display_name(process: &str) -> String {
    match process {
        "msedge" => "Edge",
        "chrome" => "Chrome",
        "firefox" => "Firefox",
        "brave" => "Brave",
        "opera" => "Opera",
        "vivaldi" => "Vivaldi",
        "arc" => "Arc",
        "360se" | "360chrome" => "360浏览器",
        "qqbrowser" => "QQ浏览器",
        _ => process,
    }
    .to_string()
}

/// 从任意屏幕矩形取最大内接 16:9 区域
fn inset_16_9(left: i32, top: i32, width: i32, height: i32) -> ClientRect {
    let w = width.max(1);
    let h = height.max(1);
    let fit_by_height_w = ((h as f64) * 16.0 / 9.0).round().max(1.0) as i32;
    let (vp_w, vp_h) = if fit_by_height_w <= w {
        (fit_by_height_w, h)
    } else {
        ((w), (((w as f64) * 9.0 / 16.0).round().max(1.0) as i32).min(h))
    };
    ClientRect {
        left: left + (w - vp_w) / 2,
        top: top + (h - vp_h) / 2,
        width: vp_w,
        height: vp_h,
    }
}

/// 对矩形取最大内接居中 16:9 区域
pub fn inset_16_9_rect(rect: &ClientRect) -> ClientRect {
    inset_16_9(rect.left, rect.top, rect.width, rect.height)
}

struct CloudPageInfo {
    rect: ClientRect,
    title: Option<String>,
}

/// 通过 UI Automation 定位浏览器页面中的云游戏区域。
/// 页面内容区通常位于标签栏/地址栏下方；若开发者工具停靠在一侧，Document 区域会自然排除工具区。
fn find_cloud_page_rect(hwnd: HWND) -> Option<CloudPageInfo> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let uia: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
        let root = uia.ElementFromHandle(hwnd).ok()?;
        let condition = uia.CreateTrueCondition().ok()?;
        let elements = root.FindAll(TreeScope_Descendants, &condition).ok()?;
        let len = elements.Length().ok()?;
        let mut best_doc: Option<(i64, RECT)> = None;
        let mut best_img: Option<(i64, RECT)> = None;
        for i in 0..len {
            let Ok(el) = elements.GetElement(i) else { continue };
            let Ok(ct) = el.CurrentControlType() else { continue };
            let is_doc = ct == UIA_DocumentControlTypeId;
            let is_img = ct == UIA_ImageControlTypeId;
            if !is_doc && !is_img {
                continue;
            }
            let name = el.CurrentName().map(|s| s.to_string()).unwrap_or_default();
            if name.to_lowercase().contains("devtools") {
                continue;
            }
            let Ok(r) = el.CurrentBoundingRectangle() else { continue };
            let w = r.right - r.left;
            let h = r.bottom - r.top;
            if w < 320 || h < 180 {
                continue;
            }
            if (w as f64) / (h.max(1) as f64) < 1.1 {
                continue;
            }
            let area = w as i64 * h as i64;
            if is_doc {
                if !name.is_empty() && best_doc.map_or(true, |(a, _)| area > a) {
                    best_doc = Some((area, r));
                }
            } else if best_img.map_or(true, |(a, _)| area > a) {
                best_img = Some((area, r));
            }
        }
        let (doc_has_name, r) = if let Some((_, r)) = best_doc {
            (true, r)
        } else {
            (false, best_img?.1)
        };
        let title = if doc_has_name {
            // 重新从 Document 读取名称用于连接状态展示
            let mut page_title = None;
            for i in 0..len {
                let Ok(el) = elements.GetElement(i) else { continue };
                let Ok(ct) = el.CurrentControlType() else { continue };
                if ct != UIA_DocumentControlTypeId {
                    continue;
                }
                let name = el.CurrentName().map(|s| s.to_string()).unwrap_or_default();
                if name.is_empty() || name.to_lowercase().contains("devtools") {
                    continue;
                }
                let Ok(er) = el.CurrentBoundingRectangle() else { continue };
                if er.left == r.left && er.top == r.top && er.right == r.right && er.bottom == r.bottom {
                    page_title = Some(name);
                    break;
                }
            }
            page_title
        } else {
            None
        };
        Some(CloudPageInfo {
            rect: ClientRect {
                left: r.left,
                top: r.top,
                width: r.right - r.left,
                height: r.bottom - r.top,
            },
            title,
        })
    }
}

/// 云游戏临时调整窗口尺寸的恢复守卫：截图结束后恢复浏览器原始位置与大小/最大化状态。
pub struct CloudWindowGuard {
    hwnd: isize,
    original: RECT,
    was_maximized: bool,
}

impl Drop for CloudWindowGuard {
    fn drop(&mut self) {
        let hwnd = HWND(self.hwnd as *mut _);
        unsafe {
            if !IsWindow(Some(hwnd)).as_bool() {
                return;
            }
            if self.was_maximized {
                let _ = ShowWindow(hwnd, SW_MAXIMIZE);
            } else {
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    self.original.left,
                    self.original.top,
                    self.original.right - self.original.left,
                    self.original.bottom - self.original.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
    }
}

/// 云游戏目标画面尺寸：取页面最大内接 16:9；若宽高均超过 1920×1080，则限制为 1920×1080。
pub fn cloud_capture_target(rect: &ClientRect) -> (i32, i32) {
    let fit = inset_16_9_rect(rect);
    if fit.width > 1920 && fit.height > 1080 {
        (1920, 1080)
    } else {
        (fit.width, fit.height)
    }
}

/// 云游戏页面在非 16:9 或超过 1920×1080 时，云端拖拽映射与本地客户端不一致；
/// 临时收缩浏览器窗口使页面内容区变为目标 16:9 尺寸，截图结束后由 `CloudWindowGuard` 恢复。
/// 返回 None 表示当前尺寸已满足要求，无需调整。
pub fn prepare_cloud_16_9_window(
    window_info: &mut WindowInfo,
) -> AppResult<Option<CloudWindowGuard>> {
    if !window_info.is_cloud {
        return Ok(None);
    }
    let hwnd = HWND(window_info.hwnd as *mut _);
    unsafe {
        let raw = window_info.client_rect;
        let (desired_w, desired_h) = cloud_capture_target(&raw);
        if (raw.width - desired_w).abs() <= 4 && (raw.height - desired_h).abs() <= 4 {
            return Ok(None);
        }

        let was_maximized = IsZoomed(hwnd).as_bool();
        let mut original = RECT::default();
        GetWindowRect(hwnd, &mut original)?;
        if was_maximized {
            let _ = ShowWindow(hwnd, SW_RESTORE);
            std::thread::sleep(std::time::Duration::from_millis(80));
        }

        let mut current_rect = raw;
        let mut current_outer = RECT::default();
        GetWindowRect(hwnd, &mut current_outer)?;
        for _ in 0..2 {
            let dw = desired_w - current_rect.width;
            let dh = desired_h - current_rect.height;
            if dw.abs() <= 4 && dh.abs() <= 4 {
                break;
            }
            let new_w = (current_outer.right - current_outer.left + dw).max(480);
            let new_h = (current_outer.bottom - current_outer.top + dh).max(320);
            let _ = SetWindowPos(
                hwnd,
                None,
                current_outer.left,
                current_outer.top,
                new_w,
                new_h,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            std::thread::sleep(std::time::Duration::from_millis(260));
            GetWindowRect(hwnd, &mut current_outer)?;
            if let Some(page) = find_cloud_page_rect(hwnd) {
                current_rect = page.rect;
            } else {
                current_rect = ClientRect {
                    left: current_rect.left,
                    top: current_rect.top,
                    width: desired_w,
                    height: desired_h,
                };
                break;
            }
        }
        window_info.client_rect = current_rect;
        Ok(Some(CloudWindowGuard {
            hwnd: window_info.hwnd,
            original,
            was_maximized,
        }))
    }
}

/// 查找当前最上层的终末地窗口：
/// - 本地客户端（Unity 窗口，标题含 Endfield/终末地）；
/// - 任意常见浏览器中的云·终末地页面（标题含终末地/Endfield，页面区域自动识别）。
///
/// 按 Windows Z 序扫描，优先使用最近激活的相关窗口，因此本地与云游戏同时打开时可通过切换窗口决定目标。
pub fn find_endfield_window() -> AppResult<Option<WindowInfo>> {
    let mut found: Option<WindowInfo> = None;
    enumerate_windows(|hwnd| {
        if found.is_some() {
            return true;
        }
        let Some(title) = get_window_title(hwnd) else {
            return false;
        };
        let lower = title.to_lowercase();
        let class = get_window_class(hwnd);
        let mut pid = 0u32;
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid as *mut u32));
        }
        let process = get_process_name(pid);
        let hwnd_raw = hwnd.0 as isize;

        if is_browser_process(&process) {
            // 浏览器云游戏：只匹配明确包含终末地/Endfield 的页面标题
            if title.contains("终末地") || lower.contains("endfield") {
                let browser = browser_display_name(&process);
                let page = find_cloud_page_rect(hwnd);
                let rect = page
                    .as_ref()
                    .map(|p| p.rect)
                    .or_else(|| get_client_rect(hwnd_raw).ok());
                if let Some(rect) = rect {
                    if rect.width > 0 && rect.height > 0 {
                        let page_title = page
                            .and_then(|p| p.title)
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| title.clone());
                        found = Some(WindowInfo {
                            title,
                            hwnd: hwnd_raw,
                            client_rect: rect,
                            is_cloud: true,
                            browser_name: browser,
                            page_title,
                        });
                        return true;
                    }
                }
            }
            return false;
        }

        let native_class = class.eq_ignore_ascii_case("UnityWndClass");
        let title_match = lower.contains("endfield") || title.contains("终末地");
        if native_class || (title_match && !class.eq_ignore_ascii_case("Tauri Window")) {
            if let Ok(rect) = get_client_rect(hwnd_raw) {
                if rect.width > 0 && rect.height > 0 {
                    found = Some(WindowInfo {
                        title: title.clone(),
                        hwnd: hwnd_raw,
                        client_rect: rect,
                        is_cloud: false,
                        browser_name: String::new(),
                        page_title: title,
                    });
                    return true;
                }
            }
        }
        false
    })?;

    if let Some(info) = found {
        *CACHED_HWND.lock().unwrap() = Some(info.hwnd);
        Ok(Some(info))
    } else {
        Ok(None)
    }
}

/// 获取窗口标题
fn get_window_title(hwnd: HWND) -> Option<String> {
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len == 0 {
            return None;
        }
        let mut buffer = vec![0u16; (len + 1) as usize];
        let copied = GetWindowTextW(hwnd, &mut buffer);
        if copied == 0 {
            return None;
        }
        String::from_utf16(&buffer[..copied as usize]).ok()
    }
}

/// 枚举所有顶层窗口，回调返回 true 表示找到目标（停止枚举）
///
/// `EnumWindows` 回调须为 C ABI 函数指针，无法直接捕获闭包。
/// 这里通过 LPARAM 传递堆上 `EnumContext` 裸指针：调用方 `Box::into_raw` 取指针，
/// `enum_proc` 借用上下文调用 callback，结束后 `Box::from_raw` 恢复所有权。
fn enumerate_windows<F>(callback: F) -> AppResult<Option<HWND>>
where
    F: FnMut(HWND) -> bool,
{
    /// 枚举上下文：携带回调与找到的窗口句柄
    struct EnumContext<F> {
        callback: F,
        found: Option<HWND>,
    }

    /// EnumWindows 回调（C ABI，泛型单态化）
    /// 通过 LPARAM 恢复 `EnumContext` 裸指针并调用 callback，true 表示停止枚举。
    extern "system" fn enum_proc<F>(hwnd: HWND, lparam: LPARAM) -> BOOL
    where
        F: FnMut(HWND) -> bool,
    {
        let ctx_ptr = lparam.0 as *mut EnumContext<F>;
        // 安全：上下文由调用方 Box 持有，EnumWindows 同步返回前指针有效
        let ctx = unsafe { &mut *ctx_ptr };
        if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
            return BOOL(1); // 跳过不可见窗口，继续枚举
        }
        if (ctx.callback)(hwnd) {
            ctx.found = Some(hwnd);
            return BOOL(0);
        }
        BOOL(1)
    }

    let ctx_box = Box::new(EnumContext {
        callback,
        found: None,
    });
    let ctx_ptr = Box::into_raw(ctx_box);

    let result = unsafe { EnumWindows(Some(enum_proc::<F>), LPARAM(ctx_ptr as isize)) };

    // 无论 EnumWindows 是否成功都必须回收 Box，避免内存泄漏
    let ctx = unsafe { Box::from_raw(ctx_ptr) };

    // 优先检查 ctx.found：回调返回 FALSE 主动停止枚举时 EnumWindows 会返回 Err
    if let Some(hwnd) = ctx.found {
        return Ok(Some(hwnd));
    }

    if let Err(err) = result {
        return Err(AppError::new(
            format!("枚举窗口失败: {}", err),
            "ENUM_WINDOWS_FAILED",
        ));
    }

    Ok(None)
}

/// 获取客户区矩形（屏幕坐标）
pub fn get_client_rect(hwnd_raw: isize) -> AppResult<ClientRect> {
    let hwnd = HWND(hwnd_raw as *mut _);
    let mut client_rect = RECT::default();
    unsafe {
        GetClientRect(hwnd, &mut client_rect)?;
    }
    let client_w = client_rect.right - client_rect.left;
    let client_h = client_rect.bottom - client_rect.top;

    let mut top_left = windows::Win32::Foundation::POINT { x: 0, y: 0 };
    unsafe {
        if !ClientToScreen(hwnd, &mut top_left).as_bool() {
            return Err(AppError::new(
                "ClientToScreen 转换失败（窗口可能已销毁）",
                "CLIENT_TO_SCREEN_FAILED",
            ));
        }
    }

    Ok(ClientRect {
        left: top_left.x,
        top: top_left.y,
        width: client_w,
        height: client_h,
    })
}

/// 激活窗口：恢复最小化并可靠地切换到前台让游戏获取焦点。
///
/// 在软件内点击「开始」时本应用仍处于前台，Windows 前台锁可能拦截
/// `SetForegroundWindow`（而游戏内按 F3 时游戏本来就在前台，所以不会触发）。
/// 这里依次尝试：附加前台线程输入队列 → 模拟 ALT 解锁 → 短暂置顶后立即恢复。
pub fn activate_window() -> AppResult<()> {
    let hwnd_raw = (*CACHED_HWND.lock().unwrap())
        .ok_or_else(|| AppError::new("未找到游戏窗口句柄", "WINDOW_FIND_FAILED"))?;
    let hwnd = HWND(hwnd_raw as *mut _);

    if !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
        *CACHED_HWND.lock().unwrap() = None;
        return Err(AppError::new(
            "游戏窗口句柄无效",
            "WINDOW_HANDLE_INVALID",
        ));
    }

    unsafe {
        // 仅在最小化时恢复，避免把最大化的游戏窗口还原成小窗改变客户区尺寸
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = ShowWindow(hwnd, SW_SHOW);

        if GetForegroundWindow() != hwnd {
            let _ = SetForegroundWindow(hwnd);
        }

        // 1) 附加前台线程到当前线程的输入队列后再尝试激活/聚焦
        if GetForegroundWindow() != hwnd {
            let fg = GetForegroundWindow();
            let fg_thread = if fg.0.is_null() {
                0
            } else {
                GetWindowThreadProcessId(fg, None)
            };
            let cur_thread = GetCurrentThreadId();
            let attached = fg_thread != 0
                && fg_thread != cur_thread
                && AttachThreadInput(cur_thread, fg_thread, true).as_bool();
            let _ = BringWindowToTop(hwnd);
            let _ = SetForegroundWindow(hwnd);
            let _ = SetFocus(Some(hwnd));
            if attached {
                let _ = AttachThreadInput(cur_thread, fg_thread, false);
            }
        }

        // 2) 模拟一次 ALT 按键，解除 Windows 前台锁后重试
        if GetForegroundWindow() != hwnd {
            keybd_event(VK_MENU.0 as u8, 0, KEYBD_EVENT_FLAGS(0), 0);
            keybd_event(VK_MENU.0 as u8, 0, KEYEVENTF_KEYUP, 0);
            let _ = SetForegroundWindow(hwnd);
            let _ = BringWindowToTop(hwnd);
        }

        // 3) 最后兜底：短暂置顶再立刻取消置顶（不改变位置/大小/最大化状态）
        if GetForegroundWindow() != hwnd {
            let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW;
            let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, flags);
            let _ = SetForegroundWindow(hwnd);
            let _ = BringWindowToTop(hwnd);
            let _ = SetWindowPos(hwnd, Some(HWND_NOTOPMOST), 0, 0, 0, 0, flags);
        }
    }

    // 等待 500ms 让窗口完成激活（避免过长延迟）
    std::thread::sleep(std::time::Duration::from_millis(500));

    let foreground_ok = unsafe { GetForegroundWindow() == hwnd };
    if !foreground_ok {
        return Err(AppError::new(
            "无法将终末地窗口切换到前台，请点击一次游戏窗口或稍后重试",
            "WINDOW_ACTIVATE_FAILED",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: i32, top: i32, width: i32, height: i32) -> ClientRect {
        ClientRect { left, top, width, height }
    }

    #[test]
    fn viewport_16_9_keeps_full_client() {
        for (w, h) in [(1280, 720), (1920, 1080), (2560, 1440)] {
            let vp = virtual_viewport(&rect(100, 50, w, h));
            assert_eq!((vp.left, vp.top, vp.width, vp.height), (100, 50, w, h));
            assert!((vp.scale_x - 1.0).abs() < 1e-9);
            assert!((vp.scale_y - 1.0).abs() < 1e-9);
        }
    }

    #[test]
    fn viewport_ultrawide_centers_and_keeps_height() {
        // 3440×1440（21:9）→ 居中 2560×1440
        let vp = virtual_viewport(&rect(0, 0, 3440, 1440));
        assert_eq!((vp.left, vp.top, vp.width, vp.height), (440, 0, 2560, 1440));
        assert!((vp.scale_x - 1.0).abs() < 1e-9);
        assert!((vp.scale_y - 2560.0 / 3440.0).abs() < 1e-6);
    }

    #[test]
    fn viewport_tall_centers_and_keeps_width() {
        // 1920×1200（16:10）→ 居中 1920×1080
        let vp = virtual_viewport(&rect(10, 20, 1920, 1200));
        assert_eq!((vp.left, vp.top, vp.width, vp.height), (10, 80, 1920, 1080));
        assert!((vp.scale_x - 0.9).abs() < 1e-9);
        assert!((vp.scale_y - 1.0).abs() < 1e-9);
    }

    #[test]
    fn viewport_1280x1024_uses_cross_axis_scale() {
        // 1280×1024 → 1280×720 有效视口：水平取高度比例，垂直取宽度比例
        let vp = virtual_viewport(&rect(0, 0, 1280, 1024));
        assert_eq!((vp.width, vp.height), (1280, 720));
        assert!((vp.scale_x - 720.0 / 1024.0).abs() < 1e-9);
        assert!((vp.scale_y - 1.0).abs() < 1e-9);
        assert!((vp.scale_by_height - 720.0 / 1024.0).abs() < 1e-9);
    }

    #[test]
    fn cloud_capture_target_clamps_large_pages() {
        let small = rect(0, 0, 1641, 741);
        assert_eq!(cloud_capture_target(&small), (1317, 741));
        let huge = rect(0, 0, 2560, 1300);
        assert_eq!(cloud_capture_target(&huge), (1920, 1080));
        let exact = rect(0, 0, 1920, 1080);
        assert_eq!(cloud_capture_target(&exact), (1920, 1080));
    }

    #[test]
    fn inset_16_9_centers_page_rect() {
        let r = inset_16_9(269, 141, 2198, 880);
        assert_eq!((r.width, r.height), (1564, 880));
        assert_eq!((r.left, r.top), (586, 141));
    }

    #[test]
    fn viewport_min_size_holds_1280x720() {
        // 大于 1280×720 的任意比例，内接 16:9 区域始终 ≥1280×720
        for (w, h) in [(1280, 720), (1280, 1024), (1920, 800), (3440, 1440), (1366, 768)] {
            let vp = virtual_viewport(&rect(0, 0, w, h));
            assert!(vp.width >= 1280, "{w}x{h} 得到 {}x{}", vp.width, vp.height);
            assert!(vp.height >= 720, "{w}x{h} 得到 {}x{}", vp.width, vp.height);
        }
    }
}
