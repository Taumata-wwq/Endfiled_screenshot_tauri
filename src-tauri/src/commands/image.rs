use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager, State};

use crate::error::{AppError, AppResult};
use crate::models::session::CropBox;
use crate::services::persistence::DbState;
use crate::services::resolve_unique_path;
use crate::services::stitcher;

/// 导出图像：解码源文件 → 裁剪 → 编码 → 写入唯一路径，并回写 session。
/// 同时为裁剪图生成 400px 缩略图写入缩略图目录，供历史记录网格预览。
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn export_image(
    app: AppHandle,
    source_path: String,
    crop: Option<CropBox>,
    format: String,
    quality: u8,
    output_path: String,
    session_id: Option<i64>,
    crop_box_json: Option<String>,
    db: State<'_, DbState>,
) -> AppResult<String> {
    // 缩略图目录：优先 settings 的 thumbnail_folder，空则回退 app_data_dir/thumbnails
    let thumbnail_dir: PathBuf = db
        .get_setting("thumbnail_folder")?
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            app.path()
                .app_data_dir()
                .map(|d| d.join("thumbnails"))
                .unwrap_or_else(|_| PathBuf::from("thumbnails"))
        });

    let output_for_block = output_path.clone();
    let thumbnail_dir_for_block = thumbnail_dir.clone();
    let (actual_path, thumbnail_path) = tokio::task::spawn_blocking(move || -> AppResult<(String, Option<String>)> {
        if !Path::new(&source_path).exists() {
            return Err(AppError::new(
                format!("源文件不存在: {}", source_path),
                "SOURCE_NOT_FOUND",
            ));
        }
        let data = std::fs::read(&source_path).map_err(|e| AppError::new(
            format!("读取源文件失败: {}", e),
            "IO_ERROR",
        ))?;

        let dynamic = image::load_from_memory(&data)
            .map_err(|e| AppError::new(format!("解码图像失败: {}", e), "IMAGE_DECODE_ERROR"))?;
        let mut rgba = dynamic.to_rgba8();

        if let Some(c) = crop {
            rgba = stitcher::crop_image(&rgba, (c.x, c.y, c.w, c.h))?;
        }

        let format_upper = format.to_uppercase();
        let bytes: Vec<u8> = match format_upper.as_str() {
            "JPG" | "JPEG" => stitcher::encode_jpeg(&rgba, quality)?,
            "PNG" => stitcher::encode_png(&rgba, false)?,
            _ => return Err(AppError::new(
                format!("不支持的图像格式: {}", format),
                "INVALID_FORMAT",
            )),
        };

        let path_obj = Path::new(&output_for_block);
        if let Some(parent) = path_obj.parent() {
            std::fs::create_dir_all(parent).map_err(|e| AppError::new(
                format!("创建输出目录失败: {}", e),
                "IO_ERROR",
            ))?;
        }
        let unique_path = resolve_unique_path(path_obj);
        std::fs::write(&unique_path, &bytes).map_err(|e| AppError::new(
            format!("写入文件失败: {}", e),
            "IO_ERROR",
        ))?;

        let thumb_path = generate_crop_thumbnail(&rgba, &unique_path, &thumbnail_dir_for_block);
        Ok((unique_path.to_string_lossy().to_string(), thumb_path))
    })
    .await
    .map_err(|e| AppError::new(format!("导出任务执行失败: {}", e), "TASK_JOIN_ERROR"))??;

    if let Some(sid) = session_id {
        let crop_box_str = crop_box_json.as_deref();
        if let Err(e) = db.update_session_paths(sid, None, Some(&actual_path), thumbnail_path.as_deref(), crop_box_str) {
            eprintln!("警告：回写 session 路径失败: {}", e);
        }
    }

    Ok(actual_path)
}

/// 生成裁剪图的缩略图并写入缩略图目录，返回其路径；失败返回 None（不阻断导出）
fn generate_crop_thumbnail(
    rgba: &image::RgbaImage,
    unique_path: &Path,
    thumbnail_dir: &Path,
) -> Option<String> {
    let thumb_bytes = stitcher::generate_thumbnail(rgba, 400).ok()?;
    let stem = unique_path.file_stem().and_then(|s| s.to_str()).unwrap_or("crop");
    let thumb_path = thumbnail_dir.join(crate::services::thumbnail_file_name(stem));
    std::fs::create_dir_all(thumbnail_dir).ok()?;
    std::fs::write(&thumb_path, &thumb_bytes).ok()?;
    Some(thumb_path.to_string_lossy().to_string())
}

/// 文件信息（字节大小 + 图片像素尺寸）
#[derive(serde::Serialize)]
pub struct FileInfo {
    pub size: u64,
    pub width: u32,
    pub height: u32,
}

/// 获取图片文件的字节大小与像素尺寸（尺寸仅读取文件头，不解码全图）
#[tauri::command]
pub fn get_file_info(path: String) -> AppResult<FileInfo> {
    let size = std::fs::metadata(&path)
        .map_err(|e| AppError::new(format!("读取文件信息失败: {}", e), "IO_ERROR"))?
        .len();
    let (width, height) = image::image_dimensions(&path)
        .map_err(|e| AppError::new(format!("读取图片尺寸失败: {}", e), "IMAGE_DECODE_ERROR"))?;
    Ok(FileInfo { size, width, height })
}
