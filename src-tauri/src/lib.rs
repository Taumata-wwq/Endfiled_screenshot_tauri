use std::sync::Arc;

use tauri::Manager;

mod commands;
mod error;
mod models;
mod services;

use services::auto_capture::AutoCapture;
use services::persistence::DbState;

pub use services::uac::{is_admin, relaunch_as_admin_and_wait};

pub fn run() {
    tauri::Builder::default()
        // 单实例：重复启动时聚焦已有窗口，避免双进程争抢 SQLite 与全局热键（须最先注册）
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .setup(|app| {
            let handle = app.handle().clone();

            // 启动时清理上次异常退出可能遗留的鼠标中键按下状态
            services::input::release_middle_button();

            let db = DbState::init(&handle)?;
            app.manage(db);

            // AutoCapture 全局单例
            let auto_capture = Arc::new(AutoCapture::new(handle));
            app.manage(auto_capture);

            // F3 热键注册失败不阻止启动
            if let Err(e) = services::hotkey::register_hotkeys(app.handle()) {
                eprintln!("警告：全局热键注册失败: {}", e);
            }

            if let Err(e) = services::window_state::restore_window_state(app.handle()) {
                eprintln!("警告：窗口状态恢复失败: {}", e);
            }

            if let Err(e) = services::window_state::init_window_state_listener(app.handle()) {
                eprintln!("警告：窗口事件监听初始化失败: {}", e);
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            // capture
            commands::capture::start_capture,
            commands::capture::stop_capture,
            commands::capture::get_preview_image,
            commands::capture::get_preview_path,
            commands::capture::set_preview_path,
            // image
            commands::image::export_image,
            commands::image::get_file_info,
            // clipboard
            commands::clipboard::copy_text_to_clipboard,
            commands::clipboard::copy_image_to_clipboard,
            // config
            commands::config::list_regions,
            commands::config::upsert_region,
            commands::config::delete_region,
            commands::config::list_scroll_modes,
            commands::config::derive_all_counts,
            commands::config::derive_effective_counts,
            commands::config::derive_region_from_target,
            commands::config::get_game_window_status,
            // settings
            commands::settings::set_setting,
            commands::settings::get_all_settings,
            commands::settings::reset_data,
            // update
            commands::update::check_update,
            commands::update::download_update,
            // history
            commands::history::list_sessions,
            commands::history::delete_session,
            commands::history::delete_screenshot,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app_handle, event| {
            if matches!(
                event,
                tauri::RunEvent::ExitRequested { .. } | tauri::RunEvent::Exit
            ) {
                // 退出前先停止采集并等待当前拖拽收尾，再兜底释放中键，
                // 防止采集过程中退出导致游戏窗口持续持有鼠标捕获
                let mut was_running = false;
                if let Some(auto_capture) = app_handle.try_state::<Arc<AutoCapture>>() {
                    was_running = auto_capture.is_running();
                    auto_capture.stop();
                }
                if was_running {
                    std::thread::sleep(std::time::Duration::from_millis(250));
                }
                services::input::release_middle_button();
            }
        });
}