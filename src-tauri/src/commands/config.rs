use tauri::State;

use crate::error::AppResult;
use crate::models::region::RegionConfig;
use crate::models::scroll_mode::{clamp_capture_region, AllCountsResult, ScrollMode};
use crate::services::persistence::DbState;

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

/// 从 0次记录的 target 推导指定次数的完整 RegionConfig
/// 大地图/自定义直接返回数据库值，不参与推导
#[tauri::command]
pub fn derive_region_from_target(
    db: State<'_, DbState>,
    region_name: String,
    aspect_ratio: String,
    scroll_mode: String,
) -> AppResult<Option<RegionConfig>> {
    db.derive_region_from_target(&region_name, &aspect_ratio, &scroll_mode)
}
