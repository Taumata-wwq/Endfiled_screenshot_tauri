//! 图像拼接：增量拼接缓冲 + PNG/JPG 编码 + 裁剪

use std::io::Cursor;

use image::codecs::png::{PngEncoder, CompressionType, FilterType};
use image::{imageops, ImageFormat, RgbaImage};

use crate::error::{AppError, AppResult};

/// 增量拼接缓冲：预分配完整网格大图，截图循环中每截到一片立即贴入，
/// 拼接与拖拽截图时间重叠，采集结束只剩裁剪（拼接阶段整体消失）。
///
/// 贴入顺序为蛇形遍历的到达序；行间重叠带由后贴的行覆盖，
/// 与原先按行升序整体粘贴的语义一致，输出逐像素相同。
/// 相比"先收集全部瓷砖再拼接"，峰值内存少一份瓷砖列表（约数百 MB）。
pub struct StitchBuffer {
    buf: RgbaImage,
    tile_w: u32,
    tile_h: u32,
    step_x: u32,
    step_y: u32,
    max_row: u32,
    max_col: u32,
    count: u32,
}

impl StitchBuffer {
    /// 按完整网格预分配输出缓冲。
    pub fn new(tile: (u32, u32), grid: (u32, u32), overlap: (f64, f64)) -> AppResult<Self> {
        let (tile_w, tile_h) = tile;
        let (rows, cols) = grid;
        if tile_w == 0 || tile_h == 0 {
            return Err(AppError::new("子图尺寸不能为 0", "STITCH_INVALID_SIZE"));
        }
        if rows == 0 || cols == 0 {
            return Err(AppError::new("网格行列数必须大于 0", "STITCH_INVALID_GRID"));
        }
        let step_x = tile_w.saturating_sub((tile_w as f64 * overlap.0) as u32).max(1);
        let step_y = tile_h.saturating_sub((tile_h as f64 * overlap.1) as u32).max(1);
        let total_w = step_x.saturating_mul(cols - 1).saturating_add(tile_w);
        let total_h = step_y.saturating_mul(rows - 1).saturating_add(tile_h);
        Ok(Self {
            buf: RgbaImage::new(total_w, total_h),
            tile_w,
            tile_h,
            step_x,
            step_y,
            max_row: 0,
            max_col: 0,
            count: 0,
        })
    }

    /// 贴入一张瓷砖（行内各列横向不重叠；蛇形到达序保证行间覆盖语义正确）
    pub fn paste(&mut self, row: u32, col: u32, tile: &RgbaImage) {
        let paste_x = col.saturating_mul(self.step_x);
        let paste_y = row.saturating_mul(self.step_y);
        let (buf_w, buf_h) = self.buf.dimensions();
        if paste_x >= buf_w || paste_y >= buf_h {
            return; // 超出预分配网格（网格与 region 不一致时的防御）
        }
        let (src_w, src_h) = tile.dimensions();
        let copy_w = src_w.min(buf_w.saturating_sub(paste_x));
        let copy_h = src_h.min(buf_h.saturating_sub(paste_y));
        if copy_w == 0 || copy_h == 0 {
            return;
        }
        let dst_stride = buf_w as usize * 4;
        let src_stride = src_w as usize * 4;
        let copy_bytes = copy_w as usize * 4;
        let dst_buf = std::ops::DerefMut::deref_mut(&mut self.buf);
        let dst_ptr = dst_buf.as_mut_ptr();
        let src_buf = tile.as_raw();
        let src_ptr = src_buf.as_ptr();
        for y in 0..copy_h as usize {
            // SAFETY: 各瓷砖目标区域互不重叠，且与缓冲其余部分不重叠
            unsafe {
                std::ptr::copy_nonoverlapping(
                    src_ptr.add(y * src_stride),
                    dst_ptr.add((paste_y as usize + y) * dst_stride + paste_x as usize * 4),
                    copy_bytes,
                );
            }
        }
        self.max_row = self.max_row.max(row);
        self.max_col = self.max_col.max(col);
        self.count += 1;
    }

    /// 已贴入的瓷砖数
    pub fn count(&self) -> u32 {
        self.count
    }

    /// 当前内容边界（实际已贴入区域），无内容时为 None
    fn content_size(&self) -> Option<(u32, u32)> {
        if self.count == 0 {
            return None;
        }
        let w = self
            .max_col
            .saturating_mul(self.step_x)
            .saturating_add(self.tile_w)
            .min(self.buf.width());
        let h = self
            .max_row
            .saturating_mul(self.step_y)
            .saturating_add(self.tile_h)
            .min(self.buf.height());
        Some((w, h))
    }

    /// 渲染当前内容为低分辨率 JPEG（实时预览用）。
    /// 内容区一次拷贝到独立图后盒式降采样（SubImage 视图不满足 GenericImageView）。
    pub fn render_preview(&self, max_width: u32) -> Option<Vec<u8>> {
        let (cw, ch) = self.content_size()?;
        let content = imageops::crop_imm(&self.buf, 0, 0, cw, ch).to_image();
        let scale_w = cw.min(max_width).max(1);
        let scale_h = (((ch as f64) * (scale_w as f64 / cw as f64)).round() as u32).max(1);
        let small = imageops::thumbnail(&content, scale_w, scale_h);
        encode_jpeg(&small, 80).ok()
    }

    /// 裁剪到实际内容边界（中断的截图按最大行/列收敛）
    pub fn finalize(self) -> RgbaImage {
        let (w, h) = self.content_size().unwrap_or((1, 1));
        let w = w.min(self.buf.width());
        let h = h.min(self.buf.height());
        imageops::crop_imm(&self.buf, 0, 0, w, h).to_image()
    }
}

/// 将 `RgbaImage` 编码为 PNG 字节流
/// `fast=true` 用 Fast 压缩 + Adaptive 滤波（截图场景）；`false` 用默认设置。
pub fn encode_png(image: &RgbaImage, fast: bool) -> AppResult<Vec<u8>> {
    let mut cursor = Cursor::new(Vec::new());
    if fast {
        let encoder = PngEncoder::new_with_quality(&mut cursor, CompressionType::Fast, FilterType::Adaptive);
        image.write_with_encoder(encoder)?;
    } else {
        image.write_to(&mut cursor, ImageFormat::Png)?;
    }
    Ok(cursor.into_inner())
}

/// 将 `RgbaImage` 编码为 JPEG 字节流（透明像素按黑色处理，JPEG 不支持 alpha）。
/// 使用 jpeg-encoder（SIMD 加速）替代 image 内置编码器：大图编码快数倍。
/// 直接单趟 RGBA→RGB 转换，避免 DynamicImage 包装带来的整图 clone + 二次分配。
pub fn encode_jpeg(image: &RgbaImage, quality: u8) -> AppResult<Vec<u8>> {
    let (w, h) = image.dimensions();
    let mut rgb_buf = Vec::with_capacity(w as usize * h as usize * 3);
    for px in image.pixels() {
        let c = px.0;
        rgb_buf.extend_from_slice(&[c[0], c[1], c[2]]);
    }
    let rgb = image::RgbImage::from_raw(w, h, rgb_buf).ok_or_else(|| {
        AppError::new("RGBA→RGB 转换失败：尺寸与缓冲区不匹配", "RGB_CONVERSION_FAILED")
    })?;
    // JPEG 规范的尺寸上限即 65535（u16）
    let to_u16 = |v: u32, axis: &str| -> AppResult<u16> {
        v.try_into().map_err(|_| {
            AppError::new(format!("图像{}超出 JPEG 编码上限 (65535)", axis), "JPEG_SIZE_LIMIT")
        })
    };
    let mut buffer = Vec::new();
    jpeg_encoder::Encoder::new(&mut buffer, quality)
        .encode(rgb.as_raw(), to_u16(w, "宽度")?, to_u16(h, "高度")?, jpeg_encoder::ColorType::Rgb)
        .map_err(|e| AppError::new(format!("JPEG 编码失败: {}", e), "JPEG_ENCODE_ERROR"))?;
    Ok(buffer)
}

/// 生成缩略图字节流（JPEG，按比例缩放到指定最大宽度，Lanczos3 滤波）。
/// 两段降采样：先用盒式 thumbnail 粗降到 4× 目标尺寸，再 Lanczos3 精修，
/// 避免对亿像素级原图直接做高阶滤波（快约一个数量级，400px 缩略图画质无损感）。
pub fn generate_thumbnail(image: &RgbaImage, max_width: u32) -> AppResult<Vec<u8>> {
    let (w, h) = image.dimensions();
    if w == 0 || h == 0 {
        return Err(AppError::new("无效的图像尺寸", "INVALID_IMAGE"));
    }
    let new_w = w.min(max_width);
    let new_h = ((h as f64) * (new_w as f64 / w as f64)).round() as u32;
    let mid_w = (max_width.saturating_mul(4)).min(w).max(1);
    let mid_h = (((h as f64) * (mid_w as f64 / w as f64)).round() as u32).max(1);
    let mid: RgbaImage = if w > mid_w {
        imageops::thumbnail(image, mid_w, mid_h)
    } else {
        image.clone()
    };
    let thumb = if mid.width() > new_w {
        imageops::resize(&mid, new_w, new_h, imageops::FilterType::Lanczos3)
    } else {
        mid
    };
    encode_jpeg(&thumb, 85)
}

/// 按裁剪框裁剪图像
pub fn crop_image(image: &RgbaImage, crop_box: (u32, u32, u32, u32)) -> AppResult<RgbaImage> {
    let (x, y, w, h) = crop_box;
    let cropped: RgbaImage = imageops::crop_imm(image, x, y, w, h).to_image();
    Ok(cropped)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 构造一张纯色 10×10 测试图（颜色值 = (行+列) 标识位置）
    fn test_image(color: [u8; 4]) -> RgbaImage {
        RgbaImage::from_pixel(10, 10, image::Rgba(color))
    }

    #[test]
    fn stitch_full_grid_dimensions() {
        // 2×2 网格，overlap 20% → step = 8，总尺寸 = 10 + 8 = 18
        let mut sb = StitchBuffer::new((10, 10), (2, 2), (0.2, 0.2)).unwrap();
        sb.paste(0, 0, &test_image([1, 0, 0, 255]));
        sb.paste(0, 1, &test_image([2, 0, 0, 255]));
        sb.paste(1, 0, &test_image([3, 0, 0, 255]));
        sb.paste(1, 1, &test_image([4, 0, 0, 255]));
        assert_eq!(sb.count(), 4);
        let result = sb.finalize();
        assert_eq!(result.dimensions(), (18, 18));
    }

    /// 中断后的部分网格：finalize 按实际内容边界裁剪；行间重叠带由后贴的行覆盖
    #[test]
    fn stitch_partial_grid_crops_to_content() {
        let mut sb = StitchBuffer::new((10, 10), (2, 2), (0.2, 0.2)).unwrap();
        sb.paste(0, 0, &test_image([1, 0, 0, 255]));
        sb.paste(1, 1, &test_image([2, 0, 0, 255]));
        let result = sb.finalize();
        assert_eq!(result.dimensions(), (18, 18));
        assert_eq!(result.get_pixel(0, 0).0, [1, 0, 0, 255]);
        assert_eq!(result.get_pixel(8, 8).0, [2, 0, 0, 255]);
    }

    #[test]
    fn stitch_rejects_zero_tile_and_grid() {
        assert!(StitchBuffer::new((0, 10), (2, 2), (0.2, 0.2)).is_err());
        assert!(StitchBuffer::new((10, 10), (0, 2), (0.2, 0.2)).is_err());
    }

    #[test]
    fn encode_jpeg_outputs_jpeg_magic() {
        let img = test_image([10, 20, 30, 255]);
        let bytes = encode_jpeg(&img, 90).unwrap();
        assert_eq!(&bytes[..2], &[0xFF, 0xD8], "JPEG 魔数缺失");
    }

    #[test]
    fn encode_png_outputs_png_magic() {
        let img = test_image([10, 20, 30, 255]);
        let bytes = encode_png(&img, true).unwrap();
        assert_eq!(&bytes[..4], &[0x89, b'P', b'N', b'G'], "PNG 魔数缺失");
    }

    /// 越界裁剪由 image crate 钳制而非 panic（前端换算取整可超出 1px）
    #[test]
    fn crop_image_clamps_out_of_bounds() {
        let img = test_image([7, 7, 7, 255]);
        let cropped = crop_image(&img, (5, 5, 100, 100)).unwrap();
        assert_eq!(cropped.dimensions(), (5, 5));
    }

    /// 拼接管线基准：15×9 真实瓷砖规模（1202×700 → 10100×10100）。
    /// 测量增量贴入 + 裁剪 + 编码 + 缩略图各阶段耗时。
    /// 默认忽略，用 `cargo test --release -- --ignored` 运行。
    #[test]
    #[ignore]
    fn bench_stitch_pipeline() {
        use std::time::Instant;

        let (rows, cols) = (15u32, 9u32);
        let make_tile = |i: u32| {
            let seed = (i % 255) as u8;
            RgbaImage::from_fn(1202, 700, |x, y| {
                image::Rgba([
                    (x % 251) as u8,
                    (y % 241) as u8,
                    seed.wrapping_add((x / 7) as u8),
                    255,
                ])
            })
        };

        let t0 = Instant::now();
        let mut sb =
            StitchBuffer::new((1202, 700), (rows, cols), (0.0749, 0.0414)).expect("缓冲创建失败");
        for i in 0..rows * cols {
            sb.paste(i / cols, i % cols, &make_tile(i));
        }
        let count = sb.count();
        let stitched = sb.finalize();
        let t1 = Instant::now();
        let bytes = encode_jpeg(&stitched, 95).expect("JPEG 编码失败");
        let t2 = Instant::now();
        let thumb = generate_thumbnail(&stitched, 400).expect("缩略图失败");
        let t3 = Instant::now();

        eprintln!(
            "[bench] 尺寸={}x{} tiles={} paste+finalize={:.2?} jpeg(q95, {}KB)={:.2?} thumb({}B)={:.2?} 总计={:.2?}",
            stitched.width(), stitched.height(), count,
            t1 - t0, bytes.len() / 1024, t2 - t1, thumb.len(), t3 - t2, t3 - t0
        );
    }
}
