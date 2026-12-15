mod app_state;
mod backups;
mod commands;
mod default_app;
mod disk;
mod largefile;
mod launch;
mod locale;
mod menu;
#[cfg(target_os = "macos")]
mod message_box;
mod os_misc;
#[cfg(target_os = "macos")]
mod pdf_mac;
#[cfg(target_os = "macos")]
mod traffic_lights;
mod pdf;
mod scanner;
mod store;
mod textfile;
mod updater_ext;
mod watcher;
mod windows;

use app_state::{AppState, SharedState};
use std::path::Path;
use std::sync::Arc;
use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(launch::LaunchPaths::new())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_single_instance::init(|app, argv, cwd| {
            let paths = launch::paths_from_args(argv, Path::new(&cwd));
            if paths.is_empty() {
                windows::reopen(app);
            } else {
                launch::open(app, paths);
            }
        }))
        .register_uri_scheme_protocol("mf-asset", |_ctx, request| {
            let uri = request.uri().to_string();
            let path = os_misc::decode_asset_path(&uri).unwrap_or_default();
            match std::fs::read(&path) {
                Ok(bytes) => {
                    let mime = mime_guess::from_path(&path).first_or_octet_stream();
                    tauri::http::Response::builder()
                        .header("Content-Type", mime.as_ref())
                        .header("Access-Control-Allow-Origin", "*")
                        .body(bytes)
                        .unwrap()
                }
                Err(_) => tauri::http::Response::builder()
                    .status(404)
                    .body(Vec::new())
                    .unwrap(),
            }
        })
        .setup(|app| {
            let state = Arc::new(AppState::new(app.handle()));
            let settings = state.store.settings();
            let args = launch::paths_from_args(std::env::args(), &std::env::current_dir()?);
            let label = "main";
            // Register main before a concurrent second instance can route to a new window.
            let (launch_paths, restore) = {
                let mut windows = state.windows.lock();
                app.manage(state.clone());
                let mut paths = app.state::<launch::LaunchPaths>().take();
                paths.extend(args);
                let restore = windows::session::reserve(&mut windows, &state.store, Some(label), !paths.is_empty());
                (paths, restore)
            };

            updater_ext::initialize(app.handle());
            menu::rebuild_menu(app.handle(), &state).ok();

            if let Some(win) = app.get_webview_window(label) {
                windows::show_window(&win, &state, &settings.theme);
            }
            windows::build_restored_windows(app.handle(), &state, restore, label.into());
            if !launch_paths.is_empty() {
                windows::open_paths(app.handle(), &state, launch_paths, None)?;
            }

            Ok(())
        })
        .on_menu_event(|app, event| {
            let state = app.state::<SharedState>();
            menu::on_menu_event(app, &state, event.id().as_ref());
        })
        .invoke_handler(tauri::generate_handler![
            commands::mf_get_initial_state,
            commands::mf_renderer_ready2,
            commands::mf_close_window,
            commands::mf_close_cancelled,
            commands::mf_new_window,
            commands::mf_forward_open_paths,
            commands::mf_read_file,
            commands::mf_write_file,
            commands::mf_large_open,
            commands::mf_large_read,
            commands::mf_large_close,
            commands::mf_large_write_begin,
            commands::mf_large_write_chunk,
            commands::mf_large_write_end,
            commands::mf_large_write_abort,
            commands::mf_stat,
            commands::mf_create_file,
            commands::mf_create_dir,
            commands::mf_rename,
            commands::mf_trash,
            commands::mf_save_image,
            commands::mf_copy_file,
            commands::mf_read_binary,
            commands::mf_open_workspace,
            commands::mf_refresh_workspace,
            commands::mf_close_workspace,
            commands::mf_watch_files,
            commands::mf_search,
            commands::mf_list_headings,
            commands::mf_open_external,
            commands::mf_read_legal,
            commands::mf_import_legacy,
            commands::mf_show_item_in_folder,
            commands::mf_open_path,
            commands::mf_copy_image,
            commands::mf_set_settings,
            commands::mf_add_recent,
            commands::mf_clear_recent,
            commands::mf_set_session,
            commands::mf_set_document_state,
            commands::mf_backup_write,
            commands::mf_backup_delete,
            commands::mf_backup_stash,
            commands::mf_get_default_editor,
            commands::mf_set_default_editor,
            commands::mf_open_default_apps_settings,
            commands::mf_file_icon,
            commands::mf_export_pdf,
            commands::mf_print,
            commands::mf_update_state,
            commands::mf_update_check,
            commands::mf_update_download,
            commands::mf_update_idle,
            commands::mf_update_install,
            commands::mf_show_open_file,
            commands::mf_show_open_folder,
            #[cfg(target_os = "macos")]
            message_box::mf_show_message_box,
            pdf::mf_internal_save_pdf,
        ])
        .build(tauri::generate_context!())
        .expect("error while running tauri application")
        .run(|app, event| {
            match event {
                tauri::RunEvent::ExitRequested { api, code: None, .. } => {
                    if updater_ext::finish_if_requested(app) {
                        api.prevent_exit();
                        return;
                    }
                    #[cfg(target_os = "macos")]
                    if app.state::<SharedState>().quitting.lock().is_none() {
                        api.prevent_exit();
                    }
                }
                #[cfg(target_os = "macos")]
                tauri::RunEvent::Opened { urls } => {
                    launch::open(app, urls.into_iter().filter_map(launch::file_path).collect());
                }
                #[cfg(target_os = "macos")]
                tauri::RunEvent::Reopen { .. } => windows::reopen(app),
                _ => {}
            }
        });
}
