//! 高层输入 API：提供 do_scroll、refresh_view、move_camera 等平台无关接口

use std::thread;
use std::time::Duration;

use rand::Rng;

use crate::services::input_win;

/// 随机延迟：base * random(0.9, 1.1)
pub fn rand_delay(base: f64) -> Duration {
    let mut rng = rand::thread_rng();
    let factor = rng.gen_range(0.9..1.1);
    Duration::from_secs_f64(base * factor)
}

/// ±30ms 抖动（模拟人类操作）
pub fn jitter_30ms() -> Duration {
    let mut rng = rand::thread_rng();
    let ms = rng.gen_range(0..=60);
    Duration::from_millis(ms)
}

/// 相机移动方向
#[derive(Debug, Clone, Copy)]
pub enum CameraDirection {
    Right,
    Left,
    Down,
}

/// 拖拽最远可达边界：基于 1280×720 最小支持画面，各留 2px 安全余量。
/// 约束规则：距侧边距 + 横向拖拽 ≤ 1278；距底边 + 纵向拖拽 ≤ 718。
const DRAG_REACH_MAX_X: i32 = 1278;
const DRAG_REACH_MAX_Y: i32 = 718;

/// 计算相机拖拽的起止坐标
#[allow(clippy::too_many_arguments)]
fn calc_drag_coords(
    direction: CameraDirection,
    drag_distance: (i32, i32),
    client_left: i32,
    client_top: i32,
    client_w: i32,
    client_h: i32,
    margin_bottom: i32,
    margin_left: i32,
) -> ((i32, i32), (i32, i32)) {
    // 约束拖拽距离：起止点都需落在有效视口内（保留边距与 2px 安全余量）
    let max_dx = (client_w - margin_left - 2)
        .min(DRAG_REACH_MAX_X - margin_left)
        .max(0);
    let max_dy = (client_h - margin_bottom - 2)
        .min(DRAG_REACH_MAX_Y - margin_bottom)
        .max(0);
    let dx = drag_distance.0.min(max_dx).max(0);
    let dy = drag_distance.1.min(max_dy).max(0);

    // 横向拖拽贴近底边；纵向拖拽沿用顶部锚点（与旧逻辑一致）
    let bottom_y = client_top + client_h - margin_bottom;
    let left_x = client_left + margin_left;
    let right_x = client_left + client_w - margin_left;

    match direction {
        // 相机右移 = 从右往左拖：起点在右下角
        CameraDirection::Right => ((right_x, bottom_y), (right_x - dx, bottom_y)),
        // 相机左移 = 从左往右拖：起点在左下角
        CameraDirection::Left => ((left_x, bottom_y), (left_x + dx, bottom_y)),
        // 相机下移 = 向上拖拽：起点在顶边
        CameraDirection::Down => {
            let top_y = client_top + margin_bottom;
            ((left_x, top_y + dy), (left_x, top_y))
        }
    }
}

/// 执行相机移动（SendInput + 中键拖拽 + 随机稳定延迟）
#[allow(clippy::too_many_arguments)]
pub fn move_camera(
    direction: CameraDirection,
    drag_distance: (i32, i32),
    client_left: i32,
    client_top: i32,
    client_w: i32,
    client_h: i32,
    margin_bottom: i32,
    margin_left: i32,
    drag_duration: f64,
    stabilize_delay: f64,
) {
    let (start, end) = calc_drag_coords(
        direction,
        drag_distance,
        client_left,
        client_top,
        client_w,
        client_h,
        margin_bottom,
        margin_left,
    );
    input_win::drag_middle_sendinput(start.0, start.1, end.0, end.1, drag_duration);
    // 使用 stabilize_delay 随机延迟 + ±30ms 抖动
    thread::sleep(rand_delay(stabilize_delay) + jitter_30ms());
}

/// 兜底释放鼠标中键（清理异常中断遗留的按下状态）
pub fn release_middle_button() {
    input_win::release_middle_button();
}

/// 执行滚轮滚动
pub fn do_scroll<F>(
    scroll_count: i32,
    center_x: i32,
    center_y: i32,
    mut is_running: F,
) where
    F: FnMut() -> bool,
{
    if scroll_count <= 0 {
        return;
    }
    input_win::sendinput_move_smooth(center_x, center_y, 0.1);
    thread::sleep(Duration::from_millis(100));
    for _ in 0..scroll_count {
        if !is_running() {
            return;
        }
        // 每次仅 1 格 WHEEL_DELTA，避免滚动过大
        input_win::sendinput_scroll(-1);
        thread::sleep(Duration::from_millis(150));
    }
    thread::sleep(Duration::from_millis(500));
}

/// 拖拽刷新画面（滚轮滚动后的往返拖拽）
/// 使用客户区坐标：窗口矩形含标题栏/边框，拖拽点落在非客户区会被系统吞掉
pub fn refresh_view(
    client_left: i32,
    client_top: i32,
    margin_bottom: i32,
    margin_left: i32,
) {
    let start_x = client_left + margin_left;
    let start_y = client_top + margin_bottom;
    let end_x = start_x + 300;
    let end_y = start_y + 300;
    // 往返拖拽：end → start → end
    input_win::drag_middle_sendinput_roundtrip(end_x, end_y, start_x, start_y, 0.05);
    thread::sleep(Duration::from_millis(50));
}
