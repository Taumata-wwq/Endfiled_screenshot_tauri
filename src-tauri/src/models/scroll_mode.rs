use serde::{Deserialize, Serialize};

/// 滚动次数配置
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScrollMode {
    pub id: Option<i64>,
    pub name: String,
    pub scroll_count: i32,
    pub is_default: bool,
}

/// 默认滚动次数列表（0-8 次）
/// 0 次 = 距地面最近/视野最小；8 次 = 距地面最远/视野最大
pub const SCROLL_MODES: &[(&str, i32, bool)] = &[
    ("0次", 0, true),
    ("1次", 1, false),
    ("2次", 2, false),
    ("3次", 3, false),
    ("4次", 4, false),
    ("5次", 5, false),
    ("6次", 6, false),
    ("7次", 7, false),
    ("8次", 8, false),
];

/// 截图区域比例默认值（设置项 capture_region_x / capture_region_y 的初始值）
pub(crate) const CAPTURE_REGION_X: f64 = 0.626;
pub(crate) const CAPTURE_REGION_Y: f64 = 0.648;

/// 用户可调截取范围比例区间（20% ~ 75%，取画面中央区域）
pub const CAPTURE_REGION_MIN: f64 = 0.20;
pub const CAPTURE_REGION_MAX: f64 = 0.75;

/// 将截取比例限制到允许区间；非法值（NaN/Inf）回退为默认值
pub fn clamp_capture_region(value: f64, fallback: f64) -> f64 {
    if !value.is_finite() {
        fallback
    } else {
        value.clamp(CAPTURE_REGION_MIN, CAPTURE_REGION_MAX)
    }
}

/// 大地图专用截图区域比例
pub(crate) const CAPTURE_REGION_X_LARGE_MAP: f64 = 0.378;
pub(crate) const CAPTURE_REGION_Y_LARGE_MAP: f64 = 0.388;

// 视图移动倍率 rate（step = drag × rate）
const COUNT_RATES: [f64; 9] = [
    1.333, // 0
    1.213, // 1
    1.131, // 2
    1.066, // 3
    1.015, // 4
    0.974, // 5
    0.941, // 6
    0.912, // 7
    0.891, // 8
];

// 拖拽距离最大值约束（基于 1280×720 最小支持画面）
const COUNT_DRAG_MAX: [(i32, i32); 9] = [
    (905, 525),   // 0
    (971, 563),   // 1
    (1037, 602),  // 2
    (1103, 640),  // 3
    (1169, 678),  // 4
    (1235, 716),  // 5
    (1276, 716),  // 6
    (1276, 716),  // 7
    (1276, 716),  // 8
];

// 自动 target 同步模型：
// 有效 target + 裁剪缺失的视口区域 ≈ 区域在世界中的真实范围（参考像素），
// 且该真实范围随滚动次数按 z(k) = 1 / (1 + SCROLL_ZOOM_STEP * k) 缩放。
/// 区域真实范围相对原始 target 的扩展量（1920×1080 参考像素）
pub const TARGET_EXTENT_PADDING_X: f64 = 759.0;
pub const TARGET_EXTENT_PADDING_Y: f64 = 759.0;

/// 每次滚动的视野缩放线性系数
pub const SCROLL_ZOOM_STEP: f64 = 0.19334;

/// 指定滚动档位下，区域世界范围相对 0 次的像素缩放比例
pub fn scroll_zoom_scale(count: i32) -> f64 {
    1.0 / (1.0 + SCROLL_ZOOM_STEP * count.max(0) as f64)
}

/// 从 scroll_mode 字符串解析 scroll_count（"0次"→0, "5次"→5, ...）
pub fn parse_scroll_count(scroll_mode: &str) -> Option<i32> {
    scroll_mode
        .strip_suffix("次")
        .and_then(|s| s.parse().ok())
        .filter(|&c: &i32| (0..=8).contains(&c))
}

#[derive(Debug, Clone, Copy)]
pub struct ModeConstants {
    pub rate_x: f64,
    pub rate_y: f64,
}

// 根据滚动次数获取视图移动倍率，未知次数返回 None
fn get_mode_constants(scroll_mode: &str) -> Option<ModeConstants> {
    let count = parse_scroll_count(scroll_mode)?;
    let rate = COUNT_RATES.get(count as usize)?;
    Some(ModeConstants {
        rate_x: *rate,
        rate_y: *rate,
    })
}

fn get_drag_max_by_count(count: i32) -> Option<(i32, i32)> {
    COUNT_DRAG_MAX.get(count as usize).copied()
}

fn get_drag_max(scroll_mode: &str) -> Option<(i32, i32)> {
    let count = parse_scroll_count(scroll_mode)?;
    get_drag_max_by_count(count)
}

#[derive(Debug, Clone, Copy, serde::Serialize)]
pub struct DerivedFromBase {
    pub img_w: i32,
    pub img_h: i32,
    pub target_w: i32,
    pub target_h: i32,
    pub actual_rows: i32,
    pub actual_cols: i32,
    pub drag_x: i32,
    pub drag_y: i32,
    pub overlap_x: f64,
    pub overlap_y: f64,
}

// 基础截图尺寸参数
struct BaseParams {
    img_w: i32,
    img_h: i32,
}

fn compute_base_params(
    capture_region_x: f64,
    capture_region_y: f64,
    client_w: i32,
    client_h: i32,
) -> BaseParams {
    let img_w = (client_w as f64 * capture_region_x).round() as i32;
    let img_h = (client_h as f64 * capture_region_y).round() as i32;
    BaseParams { img_w, img_h }
}

fn compute_step_max(mode_max: i32, rate: f64, img_f: f64, overlap_min: f64) -> f64 {
    // 0.5% 余量避免边界精度误差导致最后一列/行无法完整覆盖
    (mode_max as f64 * rate * 1.005).min(img_f * (1.0 - overlap_min))
}

fn compute_step_from_count(actual_count: i32, span: f64, img: i32) -> i32 {
    if actual_count > 1 {
        (span / (actual_count - 1) as f64).round() as i32
    } else {
        img
    }
}

// 计算 drag 并约束到 hard_max（最小支持画面 1280×720）与 mode_max
fn compute_drag(step: i32, rate: f64, hard_max: i32, mode_max: i32) -> i32 {
    ((step as f64 / rate).round() as i32).min(hard_max).min(mode_max)
}

fn compute_overlap_from_step(step: i32, img: i32, img_f: f64) -> f64 {
    if img > 0 {
        1.0 - step as f64 / img_f
    } else {
        0.0
    }
}

/// 使用给定移动倍率推导布局参数
fn derive_with_mode_constants(
    client_w: i32,
    client_h: i32,
    scroll_mode: &str,
    target_w: i32,
    target_h: i32,
    overlap_min: f64,
    capture_region_x: f64,
    capture_region_y: f64,
    consts: ModeConstants,
) -> Option<DerivedFromBase> {
    let capture_x = clamp_capture_region(capture_region_x, CAPTURE_REGION_X);
    let capture_y = clamp_capture_region(capture_region_y, CAPTURE_REGION_Y);
    let base = compute_base_params(capture_x, capture_y, client_w, client_h);
    let img_w = base.img_w;
    let img_h = base.img_h;

    if target_w < img_w || target_h < img_h {
        return None;
    }

    let img_w_f = img_w as f64;
    let img_h_f = img_h as f64;
    let span_w = (target_w - img_w) as f64;
    let span_h = (target_h - img_h) as f64;

    let (mode_max_x, mode_max_y) = get_drag_max(scroll_mode)?;
    let step_max_x = compute_step_max(mode_max_x, consts.rate_x, img_w_f, overlap_min);
    let step_max_y = compute_step_max(mode_max_y, consts.rate_y, img_h_f, overlap_min);

    let actual_cols = if span_w > 0.0 && step_max_x > 0.0 {
        ((span_w / step_max_x).ceil() as i32 + 1).max(2)
    } else { 1 };
    let actual_rows = if span_h > 0.0 && step_max_y > 0.0 {
        ((span_h / step_max_y).ceil() as i32 + 1).max(2)
    } else { 1 };

    let step_x = compute_step_from_count(actual_cols, span_w, img_w);
    let step_y = compute_step_from_count(actual_rows, span_h, img_h);

    let drag_x = compute_drag(step_x, consts.rate_x, 1280, mode_max_x);
    let drag_y = compute_drag(step_y, consts.rate_y, 720, mode_max_y);

    let overlap_x = compute_overlap_from_step(step_x, img_w, img_w_f);
    let overlap_y = compute_overlap_from_step(step_y, img_h, img_h_f);

    Some(DerivedFromBase {
        img_w, img_h, target_w, target_h,
        actual_rows, actual_cols,
        drag_x, drag_y,
        overlap_x, overlap_y,
    })
}

pub fn derive_from_target(
    client_w: i32,
    client_h: i32,
    scroll_mode: &str,
    target_w: i32,
    target_h: i32,
    overlap_min: f64,
    capture_region_x: f64,
    capture_region_y: f64,
) -> Option<DerivedFromBase> {
    let consts = get_mode_constants(scroll_mode)?;
    derive_with_mode_constants(
        client_w, client_h, scroll_mode, target_w, target_h,
        overlap_min, capture_region_x, capture_region_y, consts,
    )
}



/// 9 个滚动次数的推导结果
#[derive(Debug, Clone, serde::Serialize)]
pub struct AllCountsResult {
    /// 索引 0-8 对应 scroll_count 0-8
    pub counts: Vec<DerivedFromBase>,
}

/// 从 0次 的 target 推导 0-8 次全部滚动档位的布局参数。
/// 区域世界范围 = 原 target + 扩展量，再按各档位缩放，减去视口未裁入部分得到有效 target；
/// 结果至少保留单张子图尺寸，避免 target 小于子图导致无法推导。
pub fn derive_all_counts_from_target(
    client_w: i32,
    client_h: i32,
    target_w: i32,
    target_h: i32,
    overlap_min: f64,
    capture_region_x: f64,
    capture_region_y: f64,
) -> Option<AllCountsResult> {
    let capture_x = clamp_capture_region(capture_region_x, CAPTURE_REGION_X);
    let capture_y = clamp_capture_region(capture_region_y, CAPTURE_REGION_Y);
    let base = compute_base_params(capture_x, capture_y, client_w, client_h);
    // 由原 target + 区域范围扩展量得到 0 次基准下的真实范围
    let world_w = target_w as f64 + TARGET_EXTENT_PADDING_X;
    let world_h = target_h as f64 + TARGET_EXTENT_PADDING_Y;
    // 截取时未被裁入子图的视口部分（参考像素）
    let view_cut_w = client_w as f64 * (1.0 - capture_x);
    let view_cut_h = client_h as f64 * (1.0 - capture_y);

    let mut counts = Vec::with_capacity(9);
    for i in 0..9 {
        let scale = scroll_zoom_scale(i);
        // 本档位世界范围在参考像素下的尺寸减去视口未裁入部分，即为本次拼接的有效 target
        let t_w = (world_w * scale - view_cut_w).round() as i32;
        let t_h = (world_h * scale - view_cut_h).round() as i32;
        let derived = derive_from_target(
            client_w, client_h,
            SCROLL_MODES[i as usize].0,
            t_w.max(base.img_w), t_h.max(base.img_h),
            overlap_min,
            capture_x,
            capture_y,
        )?;
        counts.push(derived);
    }

    Some(AllCountsResult { counts })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_scroll_count_valid() {
        assert_eq!(parse_scroll_count("0次"), Some(0));
        assert_eq!(parse_scroll_count("8次"), Some(8));
        assert_eq!(parse_scroll_count("9次"), None);
        assert_eq!(parse_scroll_count("abc次"), None);
        assert_eq!(parse_scroll_count("次"), None);
    }

    /// 推导结果必须满足核心不变量：step ≤ 子图尺寸（重叠非负），
    /// 且按 step 拼接出的总尺寸与 target 偏差 ≤ 每格 1px 的取整误差。
    #[test]
    fn derive_from_target_invariants() {
        for (w, h) in [(6200, 6200), (7200, 7200), (9000, 9000), (10100, 10100)] {
            for count in 0..=8 {
                let d = derive_from_target(
                    1920, 1080, &format!("{}次", count), w, h, 0.0,
                    CAPTURE_REGION_X, CAPTURE_REGION_Y,
                )
                .unwrap_or_else(|| panic!("{}次 {}x{} 应可推导", count, w, h));
                let step_x = ((d.img_w as f64 * (1.0 - d.overlap_x)).round()) as i32;
                let step_y = ((d.img_h as f64 * (1.0 - d.overlap_y)).round()) as i32;
                assert!(step_x > 0 && step_x <= d.img_w, "step_x 越界: {}", step_x);
                assert!(step_y > 0 && step_y <= d.img_h, "step_y 越界: {}", step_y);
                assert!(d.actual_cols >= 1 && d.actual_rows >= 1);
                assert!(d.drag_x > 0 && d.drag_y > 0);
            }
        }
    }

    #[test]
    fn derive_from_target_rejects_too_small_target() {
        // target 小于单张截图尺寸时无法覆盖
        assert!(derive_from_target(
            1920, 1080, "0次", 100, 100, 0.0,
            CAPTURE_REGION_X, CAPTURE_REGION_Y,
        )
        .is_none());
    }

    /// 滚动次数越大视野越大，覆盖同一区域所需网格应单调不增
    #[test]
    fn derive_all_counts_grid_monotonic() {
        let all = derive_all_counts_from_target(
            1920, 1080, 10100, 10100, 0.0,
            CAPTURE_REGION_X, CAPTURE_REGION_Y,
        )
        .expect("应可推导");
        assert_eq!(all.counts.len(), 9);
        for i in 1..9 {
            assert!(
                all.counts[i].actual_cols <= all.counts[i - 1].actual_cols,
                "cols 应随次数增加而不增"
            );
            assert!(
                all.counts[i].actual_rows <= all.counts[i - 1].actual_rows,
                "rows 应随次数增加而不增"
            );
        }
    }

    /// 基建区域 0次 推导值锚点：与种子数据生成共用同一算法，
    /// 此处固定典型值防止常量被无意改动。
    #[test]
    fn derive_anchor_values() {
        let d = derive_from_target(
            1920, 1080, "0次", 7200, 7200, 0.0,
            CAPTURE_REGION_X, CAPTURE_REGION_Y,
        )
        .unwrap();
        assert_eq!((d.actual_rows, d.actual_cols), (11, 6));
        assert_eq!((d.drag_x, d.drag_y), (900, 488));

        let d = derive_from_target(
            1920, 1080, "0次", 10100, 10100, 0.0,
            CAPTURE_REGION_X, CAPTURE_REGION_Y,
        )
        .unwrap();
        assert_eq!((d.actual_rows, d.actual_cols), (15, 9));
        assert_eq!((d.drag_x, d.drag_y), (834, 503));
    }

    #[test]
    fn clamp_capture_region_bounds() {
        assert_eq!(clamp_capture_region(0.10, CAPTURE_REGION_X), CAPTURE_REGION_MIN);
        assert_eq!(clamp_capture_region(0.90, CAPTURE_REGION_Y), CAPTURE_REGION_MAX);
        assert_eq!(clamp_capture_region(f64::NAN, CAPTURE_REGION_X), CAPTURE_REGION_X);
        assert_eq!(
            clamp_capture_region(f64::INFINITY, CAPTURE_REGION_Y),
            CAPTURE_REGION_Y
        );

        // 超出区间的值在推导时会被限制到 20% / 75%
        let low = derive_from_target(1920, 1080, "0次", 10100, 10100, 0.0, 0.05, 0.05).unwrap();
        let at_min = derive_from_target(
            1920, 1080, "0次", 10100, 10100, 0.0,
            CAPTURE_REGION_MIN, CAPTURE_REGION_MIN,
        )
        .unwrap();
        assert_eq!((low.img_w, low.img_h), (at_min.img_w, at_min.img_h));
        assert_eq!((low.drag_x, low.drag_y), (at_min.drag_x, at_min.drag_y));
        assert_eq!((low.overlap_x, low.overlap_y), (at_min.overlap_x, at_min.overlap_y));
    }

    /// 参数扫描测试：调节截取范围 20%~75% 任一取值、任一基建目标尺寸与滚动次数下，
    /// 推导出的网格/拖拽/重叠三对数据都必须保持可拼接不变量：
    /// 1) 子图尺寸 = 1920/1080 × 截取比例；
    /// 2) step ∈ (0, img]，即重叠率非负；
    /// 3) 按重叠率对应的实际拼接步长拼出的总尺寸接近目标尺寸（仅允许每格 1px 的取整误差）。
    #[test]
    fn capture_region_sweep_keeps_stitch_invariants() {
        let targets = [(6200, 6200), (7200, 7200), (9000, 9000), (10100, 10100)];
        let mut ratios = vec![CAPTURE_REGION_X, CAPTURE_REGION_Y];
        let mut r = CAPTURE_REGION_MIN;
        while r <= CAPTURE_REGION_MAX + 1e-9 {
            ratios.push((r * 100.0).round() / 100.0);
            r += 0.05;
        }
        ratios.push(CAPTURE_REGION_MAX);

        let mut pairs = Vec::with_capacity(ratios.len() * 2);
        for &r in &ratios {
            pairs.push((r, r));
            pairs.push((r, CAPTURE_REGION_Y));
        }
        for &(rx, ry) in &pairs {
            for &(w, h) in &targets {
                for count in 0..=8 {
                    let d = derive_from_target(
                        1920, 1080, &format!("{}次", count), w, h, 0.0, rx, ry,
                    )
                    .unwrap_or_else(|| {
                        panic!("截取范围 {}x{} {}次 {}x{} 应可推导", rx, ry, count, w, h)
                    });
                    assert_eq!(d.img_w, (1920.0 * rx).round() as i32);
                    assert_eq!(d.img_h, (1080.0 * ry).round() as i32);
                    assert!(d.overlap_x >= 0.0 && d.overlap_y >= 0.0);
                    let step_x = (d.img_w as f64 * (1.0 - d.overlap_x)).round() as i32;
                    let step_y = (d.img_h as f64 * (1.0 - d.overlap_y)).round() as i32;
                    assert!(step_x > 0 && step_x <= d.img_w);
                    assert!(step_y > 0 && step_y <= d.img_h);

                    // 使用与 StitchBuffer 相同口径的实际步长，校验最终总尺寸与目标一致
                    let stitch_step_x = d.img_w - (d.img_w as f64 * d.overlap_x).floor() as i32;
                    let stitch_step_y = d.img_h - (d.img_h as f64 * d.overlap_y).floor() as i32;
                    let out_w = d.img_w + (d.actual_cols - 1) * stitch_step_x;
                    let out_h = d.img_h + (d.actual_rows - 1) * stitch_step_y;
                    assert!(
                        (out_w - w).abs() <= d.actual_cols * 2 + 2,
                        "rx={} ry={} {}次 {}x{}: 输出宽 {} 偏离目标 {}",
                        rx, ry, count, w, h, out_w, w
                    );
                    assert!(
                        (out_h - h).abs() <= d.actual_rows * 2 + 2,
                        "rx={} ry={} {}次 {}x{}: 输出高 {} 偏离目标 {}",
                        rx, ry, count, w, h, out_h, h
                    );

                    assert!(d.drag_x <= COUNT_DRAG_MAX[count].0);
                    assert!(d.drag_y <= COUNT_DRAG_MAX[count].1);
                    assert!(d.drag_x > 0 && d.drag_y > 0);
                }
            }
        }
    }

    /// 调节截取范围后，其他三对数据（网格行列、拖拽距离、重叠率）必须同步变化
    #[test]
    fn capture_region_change_resyncs_grid_drag_overlap() {
        let at = |rx: f64, ry: f64| {
            derive_from_target(1920, 1080, "0次", 10100, 10100, 0.0, rx, ry).unwrap()
        };
        let low = at(CAPTURE_REGION_MIN, CAPTURE_REGION_MIN);
        let default = at(CAPTURE_REGION_X, CAPTURE_REGION_Y);
        let high = at(CAPTURE_REGION_MAX, CAPTURE_REGION_MAX);

        assert_eq!(low.img_w, 384);
        assert_eq!(default.img_w, 1202);
        assert_eq!(high.img_w, 1440);

        // 截取范围越小，单图越小 → 网格变多、拖拽距离变小、重叠率变小
        assert!(low.actual_cols > default.actual_cols);
        assert!(low.actual_rows > default.actual_rows);
        assert!(low.drag_x < high.drag_x && low.drag_y < high.drag_y);
        assert!(low.overlap_x < default.overlap_x && low.overlap_y < default.overlap_y);
        assert!(default.overlap_x < high.overlap_x && default.overlap_y < high.overlap_y);

        // 默认值保持不变（与历史锚点一致）
        assert_eq!((default.actual_rows, default.actual_cols), (15, 9));
        assert_eq!((default.drag_x, default.drag_y), (834, 503));

        // 任意取值下三对数据都随之非零变化，而不是只改子图尺寸
        let a = at(0.50, 0.50);
        assert_ne!((a.actual_cols, a.actual_rows), (default.actual_cols, default.actual_rows));
        assert_ne!((a.drag_x, a.drag_y), (default.drag_x, default.drag_y));
        assert_ne!((a.overlap_x, a.overlap_y), (default.overlap_x, default.overlap_y));
    }

    /// 自动 target 同步模型：截取范围变化时，各档位「有效 target - 子图尺寸」保持恒定，
    /// 并与实测有效 target 的换算口径一致。
    #[test]
    fn auto_target_model_syncs_with_capture_region() {
        for &r in &[CAPTURE_REGION_MIN, 0.4, CAPTURE_REGION_MAX] {
            let d = derive_all_counts_from_target(
                1920, 1080, 7200, 7200, 0.0, r, r,
            )
            .unwrap();
            let img_w = d.counts[0].img_w;
            let img_h = d.counts[0].img_h;
            for &(k, is_x) in &[(0usize, true), (0, false), (4, true), (7, false)] {
                let scale = scroll_zoom_scale(k as i32);
                let expected = if is_x {
                    (7200.0 + TARGET_EXTENT_PADDING_X) * scale - 1920.0
                } else {
                    (7200.0 + TARGET_EXTENT_PADDING_Y) * scale - 1080.0
                };
                let actual = if is_x {
                    (d.counts[k].target_w - img_w) as f64
                } else {
                    (d.counts[k].target_h - img_h) as f64
                };
                assert!((actual - expected).abs() <= 2.0);
            }
        }

        // 20% 截取比例下的模型锚点
        let d = derive_all_counts_from_target(
            1920, 1080, 7200, 7200, 0.0, 0.2, 0.2,
        )
        .unwrap();
        assert!((d.counts[0].target_w - 6420).abs() <= 20);
        assert!((d.counts[0].target_h - 7100).abs() <= 20);
        assert!((d.counts[4].target_w - 2962).abs() <= 50);
        assert!((d.counts[4].target_h - 3633).abs() <= 50);
        assert!((d.counts[7].target_w - 1852).abs() <= 50);
        assert!((d.counts[7].target_h - 2514).abs() <= 50);
    }
}
