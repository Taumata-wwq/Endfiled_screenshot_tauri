//! 检查更新与下载安装包：通过 GitHub Release API 获取最新版本，
//! 下载时优先直连 GitHub，失败后按顺序尝试可用镜像站。

use std::fs;
use std::path::Path;
use std::process::Command;

use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Manager};

use crate::error::{AppError, AppResult};

const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
const RELEASE_API: &str =
    "https://api.github.com/repos/Taumata-wwq/Endfiled_screenshot_tauri/releases/latest";
const RELEASES_PAGE: &str = "https://github.com/Taumata-wwq/Endfiled_screenshot_tauri/releases";

/// GitHub 下载失败时依次尝试的镜像前缀（格式：{mirror}/{github_url}）
const DOWNLOAD_MIRRORS: &[&str] = &[
    "https://gp.871201.xyz",
    "https://fastgit.cc",
    "https://github.cnxiaobai.com",
];

/// GitHub API 直连失败时尝试的镜像前缀（仅列出已验证可代理 API 的站点）
const API_MIRRORS: &[&str] = &["https://github.cnxiaobai.com"];

#[derive(Debug, Serialize)]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub latest_version: String,
    pub has_update: bool,
    pub release_url: String,
    pub release_notes: String,
    pub asset_name: Option<String>,
    pub download_url: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct UpdateDownloadResult {
    pub path: String,
    pub source: String,
}

fn curl_command() -> Command {
    let mut cmd = Command::new("curl.exe");
    cmd.args(["-sS", "-L", "--connect-timeout", "10"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// 解析 "v3.2.1" / "3.2.1-beta" 形式的版本号为可比较的三元组
fn parse_version(raw: &str) -> Option<(u64, u64, u64)> {
    let core = raw
        .trim()
        .trim_start_matches(['v', 'V'])
        .split(['-', '+'])
        .next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().unwrap_or("0").parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    Some((major, minor, patch))
}

fn fetch_release_from(url: &str) -> AppResult<Value> {
    let output = curl_command()
        .args([
            "-fL",
            "--max-time",
            "20",
            "-H",
            "User-Agent: zmd-prtsc-tauri",
            "-H",
            "Accept: application/vnd.github+json",
            url,
        ])
        .output()
        .map_err(|e| AppError::new(format!("无法启动 curl: {e}"), "UPDATE_CURL_ERROR"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(AppError::new(
            format!("请求 GitHub Release 失败: {stderr}"),
            "UPDATE_NETWORK_ERROR",
        ));
    }

    serde_json::from_slice(&output.stdout)
        .map_err(|e| AppError::new(format!("解析 Release 数据失败: {e}"), "UPDATE_PARSE_ERROR"))
}

fn fetch_latest_release() -> AppResult<Value> {
    let mut urls = vec![RELEASE_API.to_string()];
    urls.extend(API_MIRRORS.iter().map(|mirror| format!("{mirror}/{RELEASE_API}")));

    let mut last_err = None;
    for url in urls {
        match fetch_release_from(&url) {
            Ok(release) => return Ok(release),
            Err(err) => last_err = Some(err),
        }
    }
    Err(last_err.unwrap_or_else(|| {
        AppError::new("无法获取 Release 信息", "UPDATE_NETWORK_ERROR")
    }))
}

/// 在 Release 资源中挑选 Windows 安装包（优先 NSIS setup.exe）
fn pick_installer_asset(assets: &[Value]) -> Option<(String, String)> {
    let mut candidates: Vec<(String, String)> = Vec::new();
    for asset in assets {
        let (Some(name), Some(url)) = (
            asset.get("name").and_then(Value::as_str),
            asset.get("browser_download_url").and_then(Value::as_str),
        ) else {
            continue;
        };
        candidates.push((name.to_string(), url.to_string()));
    }
    let lower_ends = |name: &str, suffix: &str| name.to_ascii_lowercase().ends_with(suffix);
    candidates
        .iter()
        .find(|(name, _)| lower_ends(name, "-setup.exe"))
        .or_else(|| candidates.iter().find(|(name, _)| lower_ends(name, ".exe")))
        .or_else(|| candidates.iter().find(|(name, _)| lower_ends(name, ".msi")))
        .cloned()
}

fn check_update_blocking() -> AppResult<UpdateCheckResult> {
    let release = fetch_latest_release()?;
    let tag = release
        .get("tag_name")
        .and_then(Value::as_str)
        .ok_or_else(|| AppError::new("Release 数据缺少 tag_name", "UPDATE_PARSE_ERROR"))?;
    let latest_version = tag.trim_start_matches(['v', 'V']).to_string();

    let current = parse_version(CURRENT_VERSION)
        .ok_or_else(|| AppError::new("当前版本号格式错误", "UPDATE_VERSION_ERROR"))?;
    let latest = parse_version(&latest_version)
        .ok_or_else(|| AppError::new("最新版本号格式错误", "UPDATE_VERSION_ERROR"))?;

    let assets = release
        .get("assets")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let (asset_name, download_url) = match pick_installer_asset(assets) {
        Some((name, url)) => (Some(name), Some(url)),
        None => (None, None),
    };

    Ok(UpdateCheckResult {
        current_version: CURRENT_VERSION.to_string(),
        latest_version,
        has_update: latest > current,
        release_url: release
            .get("html_url")
            .and_then(Value::as_str)
            .unwrap_or(RELEASES_PAGE)
            .to_string(),
        release_notes: release
            .get("body")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        asset_name,
        download_url,
    })
}

fn valid_file_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && !name.contains(['/', '\\', ':'])
        && name != "."
        && name != ".."
}

fn download_from_url(url: &str, temp_path: &Path) -> Result<(), String> {
    let _ = fs::remove_file(temp_path);
    let output = curl_command()
        .args([
            "-fL",
            "--max-time",
            "900",
            "-o",
            &temp_path.to_string_lossy(),
            url,
        ])
        .output()
        .map_err(|e| format!("启动 curl 失败: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            "下载失败".to_string()
        } else {
            stderr
        });
    }
    let size = fs::metadata(temp_path).map(|m| m.len()).unwrap_or(0);
    if size == 0 {
        return Err("下载文件为空".to_string());
    }
    Ok(())
}

fn download_update_blocking(
    app: &AppHandle,
    url: &str,
    file_name: &str,
) -> AppResult<UpdateDownloadResult> {
    if !url.starts_with("https://github.com/") {
        return Err(AppError::new("更新下载地址来源无效", "UPDATE_URL_ERROR"));
    }
    if !valid_file_name(file_name) {
        return Err(AppError::new("更新文件名无效", "UPDATE_FILE_ERROR"));
    }

    let dir = app
        .path()
        .download_dir()
        .or_else(|_| app.path().app_data_dir().map(|d| d.join("updates")))
        .map_err(|e| AppError::new(format!("获取下载目录失败: {e}"), "UPDATE_PATH_ERROR"))?;
    fs::create_dir_all(&dir)
        .map_err(|e| AppError::new(format!("创建下载目录失败: {e}"), "UPDATE_PATH_ERROR"))?;

    let final_path = dir.join(file_name);
    let temp_path = dir.join(format!("{file_name}.part"));

    let mut urls: Vec<(String, String)> = vec![(url.to_string(), "GitHub".to_string())];
    for mirror in DOWNLOAD_MIRRORS {
        urls.push((format!("{mirror}/{url}"), mirror.to_string()));
    }

    let mut last_error = String::new();
    for (candidate, source) in urls {
        match download_from_url(&candidate, &temp_path) {
            Ok(()) => {
                let _ = fs::remove_file(&final_path);
                fs::rename(&temp_path, &final_path).map_err(|e| {
                    let _ = fs::remove_file(&temp_path);
                    AppError::new(format!("保存安装包失败: {e}"), "UPDATE_SAVE_ERROR")
                })?;
                return Ok(UpdateDownloadResult {
                    path: final_path.to_string_lossy().to_string(),
                    source,
                });
            }
            Err(err) => {
                last_error = format!("{source}: {err}");
            }
        }
    }
    let _ = fs::remove_file(&temp_path);
    Err(AppError::new(
        format!("所有下载渠道均失败（最后错误 {last_error}）"),
        "UPDATE_DOWNLOAD_ERROR",
    ))
}

#[tauri::command]
pub async fn check_update() -> AppResult<UpdateCheckResult> {
    tauri::async_runtime::spawn_blocking(check_update_blocking)
        .await
        .map_err(|e| AppError::new(format!("检查更新任务失败: {e}"), "UPDATE_TASK_ERROR"))?
}

#[tauri::command]
pub async fn download_update(
    app: AppHandle,
    url: String,
    file_name: String,
) -> AppResult<UpdateDownloadResult> {
    tauri::async_runtime::spawn_blocking(move || download_update_blocking(&app, &url, &file_name))
        .await
        .map_err(|e| AppError::new(format!("下载更新任务失败: {e}"), "UPDATE_TASK_ERROR"))?
}
