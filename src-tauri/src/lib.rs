// Miku Push! is a simple, lightweight, and open-source WeTransfer alternative for desktop.
// Copyright (C) 2025  Miku Push! Team
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License
// along with this program.  If not, see <https://www.gnu.org/licenses/>.

mod cipher;
mod client;
mod config;
mod database;
mod date_time;
mod encoder;
mod error;
mod events;
mod language;
mod macos;
mod menu;
mod mime_type;
mod resources;
mod schema;
mod server;
mod state;
mod theme;
mod upload;
mod window;

use crate::database::{DbPool, create_database_connection};
use crate::menu::setup_app_menu;
use crate::resources::unpack_resources;
use crate::server::{initialize_current_server_state, start_server_refresh};
use crate::upload::{enqueue_upload_paths, start_upload_progress_sync, start_upload_queue_worker};
use crate::window::{MAIN_WINDOW, initialize_main_window, restore_main_window};
use log::{debug, warn};
use state::{SelectedServerState, UploadsState};
use std::env;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tauri::image::Image;
use tauri::menu::{Menu, MenuEvent, MenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{App, AppHandle, Manager, RunEvent, Url, WindowEvent, Wry};
use tauri_plugin_autostart::MacosLauncher;
use tauri_plugin_deep_link::DeepLinkExt;
use tokio::time::sleep;

pub struct AppContext {
    pub db_connection: OnceLock<DbPool>,
}

type GenericResult<T> = Result<T, Box<dyn std::error::Error>>;

rust_i18n::i18n!("i18n", fallback = "en");

pub use config::*;
pub use server::Server;
pub use theme::Theme;
pub use upload::{Upload, UploadRequest};

struct AppState {
    allow_quit: AtomicBool,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            allow_quit: AtomicBool::new(false),
        }
    }
}

// Initialize all plugins and set up the application
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            Some(vec!["--tray"]),
        ))
        .plugin(tauri_plugin_os::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            on_single_instance(&app, argv)
        }))
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_fs::init())
        .plugin(tauri_plugin_http::init())
        .plugin(tauri_plugin_shell::init())
        .plugin(
            tauri_plugin_log::Builder::new()
                .level(log::LevelFilter::Error)
                .level_for("mikupush", log::LevelFilter::Debug)
                .level_for("mikupush_lib", log::LevelFilter::Debug)
                .level_for("mikupush_lib::client", log::LevelFilter::Debug)
                .timezone_strategy(tauri_plugin_log::TimezoneStrategy::UseLocal)
                .targets([
                    tauri_plugin_log::Target::new(tauri_plugin_log::TargetKind::Webview),
                    tauri_plugin_log::Target::new(tauri_plugin_log::TargetKind::Stdout),
                    tauri_plugin_log::Target::new(tauri_plugin_log::TargetKind::LogDir {
                        file_name: Some("logs".to_string()),
                    }),
                ])
                .build(),
        )
        .manage(AppContext {
            db_connection: OnceLock::new(),
        })
        .manage(UploadsState::new())
        .manage(upload::ArchivedUploadStatusSync::new())
        .manage(SelectedServerState::new())
        .manage(AppState::default())
        .setup(|app| setup_app(app))
        // Register command handlers
        .invoke_handler(tauri::generate_handler![
            upload::select_files_to_upload,
            upload::select_folders_to_upload,
            upload::enqueue_upload,
            upload::enqueue_uploads,
            upload::take_pending_upload_paths,
            upload::retry_upload,
            upload::delete_upload,
            upload::delete_archived_upload,
            upload::copy_upload_link,
            upload::copy_archived_upload_link,
            upload::cancel_upload,
            upload::list_active_uploads,
            upload::get_archived_uploads,
            upload::set_archived_uploads_view,
            upload::sync_archived_upload_statuses,
            config::get_config_value,
            config::set_config_value,
            language::get_language,
            language::set_current_language,
            server::set_connected_server,
            server::get_connected_server,
            server::get_server_by_url,
            server::get_server_by_id,
            server::create_server,
            server::update_server,
            server::find_all_servers,
            server::find_recent_servers,
            server::server_icon_url,
            server::delete_server,
            server::check_server_health,
            server::fetch_server_info,
            resources::resource_path,
            resources::openable_resource_path,
            window::open_about_window
        ])
        .build(tauri::generate_context!())
        .expect("error while running tauri application")
        .run(|app, event| match event {
            RunEvent::WindowEvent {
                label,
                event: WindowEvent::Destroyed,
                ..
            } if label == MAIN_WINDOW => {
                app.state::<upload::ArchivedUploadStatusSync>()
                    .set_server(None);
            }
            RunEvent::ExitRequested { api, .. } => {
                debug!("exit request");

                let state = app.state::<AppState>();
                if !state.allow_quit.load(Ordering::Relaxed) {
                    debug!("destroying window only and still run in background");
                    #[cfg(target_os = "macos")]
                    let _ = app.set_activation_policy(tauri::ActivationPolicy::Accessory);

                    api.prevent_exit();
                }
            }
            #[cfg(target_os = "macos")]
            RunEvent::Reopen { .. } => {
                debug!("reopen request");
                restore_main_window(app, false);
            }
            _ => {}
        });
}

fn setup_app(app: &mut App) -> GenericResult<()> {
    #[cfg(any(target_os = "linux", all(debug_assertions, windows)))]
    {
        use tauri_plugin_deep_link::DeepLinkExt;
        app.deep_link().register_all()?;
    }

    let args: Vec<String> = env::args().collect();
    let only_tray = args.contains(&"--tray".to_string());

    let deep_link = app.deep_link();
    let current_deep_links = deep_link.get_current()?;
    unpack_resources(app.app_handle())?;
    let db = setup_app_database_connection(app);
    let app_context = app.state::<AppContext>();
    app_context.db_connection.set(db.clone()).unwrap();
    language::configure_current_language(app.app_handle())?;
    setup_app_menu(app.app_handle())?;
    initialize_current_server_state(app.app_handle())?;
    start_upload_progress_sync(app.app_handle().clone());
    start_upload_queue_worker(app.app_handle().clone())?;
    start_server_refresh(app.app_handle().clone(), db.clone());
    upload::start_archived_upload_status_sync(app.app_handle().clone(), db);

    #[cfg(target_os = "macos")]
    if only_tray {
        let app_handle = app.app_handle().clone();
        let _ = app_handle.set_activation_policy(tauri::ActivationPolicy::Accessory);
    }

    if !only_tray {
        let hidden = current_deep_links.is_some();
        initialize_main_window(app.app_handle(), hidden);
    }

    #[cfg(target_os = "macos")]
    let icon = Image::from(tauri::include_image!("icons/tray_icon.png"));
    #[cfg(target_os = "windows")]
    let icon = Image::from(tauri::include_image!("icons/tray_icon.ico"));
    #[cfg(target_os = "linux")]
    let icon = Image::from(tauri::include_image!("icons/tray_icon.png"));

    TrayIconBuilder::new()
        .icon(icon)
        .menu(&setup_tray_menu(&app))
        .show_menu_on_left_click(true)
        .on_menu_event(|app, event| execute_tray_event(app, event))
        .build(app)?;

    let app_handle = app.app_handle().clone();
    deep_link.on_open_url(move |event| {
        process_deep_links(&app_handle, event.urls());

        let app_handle = app_handle.clone();
        tauri::async_runtime::spawn(async move {
            restore_main_window(&app_handle, true);
        });
    });

    if let Some(links) = current_deep_links {
        debug!("found current deep-link, launching processing task");
        let app_handle = app.app_handle().clone();
        launch_process_deep_link(&app_handle, links);
    }

    let app_handle = app.app_handle().clone();
    let requested_paths = get_requested_paths_from_args(args);
    if requested_paths.len() > 0 {
        if let Err(err) = enqueue_upload_paths(&app_handle, requested_paths, true) {
            warn!("error starting upload from program args: {:?}", err);
        }
    }

    Ok(())
}

fn launch_process_deep_link(app_handle: &AppHandle, deep_links: Vec<Url>) {
    let app_handle = app_handle.clone();
    tauri::async_runtime::spawn(async move {
        // wait to ensure windows is initialized
        sleep(Duration::from_millis(200)).await;
        process_deep_links(&app_handle, deep_links);
    });
}

fn setup_tray_menu(app: &App) -> Menu<Wry> {
    let show_item = MenuItem::with_id(app, "show", "Show", true, None::<&str>).unwrap();
    let quit_item = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>).unwrap();

    Menu::with_items(app, &[&show_item, &quit_item]).unwrap()
}

fn execute_tray_event(app: &AppHandle, event: MenuEvent) {
    match event.id.as_ref() {
        "quit" => {
            let state = app.state::<AppState>();
            state.allow_quit.store(true, Ordering::Relaxed);
            app.exit(0);
        }
        "show" => {
            restore_main_window(app, false);
        }
        &_ => {}
    }
}

fn setup_app_database_connection(app: &App) -> DbPool {
    let app_dir = app.path().app_data_dir().unwrap();
    let database_file = app_dir.join("mikupush.db");
    debug!("sqlite database file: {:?}", database_file);

    if !database_file.exists() {
        debug!("sqlite database file does not exist, creating file...");
        std::fs::create_dir_all(app_dir).unwrap();
        std::fs::File::create(&database_file).unwrap();
        debug!("sqlite database file created on: {:?}", database_file);
    }

    let database_url = format!("sqlite://{}", database_file.to_str().unwrap());
    create_database_connection(&database_url)
}

fn process_deep_links(app_handle: &AppHandle, urls: Vec<Url>) {
    debug!("processing deep-links: {:?}", urls);

    for url in urls {
        debug!("deep-link handled: {:?}", url);
        let path = url.path();

        if path.starts_with("/share") {
            upload::enqueue_uploads_from_deep_link(
                &app_handle,
                path.replace("/share/", "").as_str(),
            );
        }
    }
}

fn on_single_instance(app_handle: &AppHandle, argv: Vec<String>) {
    debug!("on single instance event arguments: {:?}", &argv);
    let launch_restore_main_window = |app_handle: &AppHandle, hidden: bool| {
        let app_handle = app_handle.clone();
        tauri::async_runtime::spawn(async move {
            debug!(
                "restoring {} window from single instance event",
                MAIN_WINDOW
            );
            #[cfg(target_os = "windows")]
            sleep(Duration::from_millis(200)).await;
            restore_main_window(&app_handle, hidden);
        });
    };

    let requested_paths = get_requested_paths_from_args(argv);
    if requested_paths.len() > 0 {
        if let Err(err) = enqueue_upload_paths(app_handle, requested_paths, true) {
            warn!(
                "error starting upload from single instance event: {:?}",
                err
            );
        }
    } else {
        launch_restore_main_window(app_handle, false);
    }
}

fn get_requested_paths_from_args(args: Vec<String>) -> Vec<String> {
    if args.len() == 0 {
        return vec![];
    }

    let requested_paths: Vec<String> = args
        .iter()
        .filter(|arg| arg.ne(&"--tray"))
        .map(|arg| arg.to_string())
        .collect();

    if requested_paths.len() > 1 {
        Vec::from(&requested_paths[1..])
    } else {
        vec![]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_get_requested_paths_from_args_should_return_empty_vec_when_no_args_provided() {
        let args: Vec<String> = vec![];
        let requested_paths = get_requested_paths_from_args(args);

        assert_eq!(requested_paths.len(), 0);
    }

    #[test]
    fn test_get_requested_paths_from_args_should_return_empty_vec_when_no_valid_args_provided() {
        let args: Vec<String> = vec!["/usr/bin/mikupush".to_string(), "--tray".to_string()];
        let requested_paths = get_requested_paths_from_args(args);

        assert_eq!(requested_paths.len(), 0);
    }

    #[test]
    fn test_get_requested_paths_from_args_should_return_valid_paths() {
        let args: Vec<String> = vec![
            "/usr/bin/mikupush".to_string(),
            "--tray".to_string(),
            "/example/path/to/file.txt".to_string(),
        ];

        let requested_paths = get_requested_paths_from_args(args);

        assert_eq!(requested_paths.len(), 1);
        assert_eq!(requested_paths[0], "/example/path/to/file.txt");
    }
}
