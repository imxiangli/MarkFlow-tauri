mod app_state;
mod backups;
mod commands;
mod default_app;
mod largefile;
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
use std::sync::Arc;
use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            let paths: Vec<String> = argv.into_iter().skip(1).filter(|a| !a.starts_with('-')).collect();
            if !paths.is_empty() {
                let state = app.state::<SharedState>();
                let _ = tauri::async_runtime::block_on(windows::open_paths(app, &state, paths));
            } else if app.webview_windows().is_empty() {
                let state = app.state::<SharedState>();
                let _ = tauri::async_runtime::block_on(windows::create_window(app, &state, vec![], false));
            }
        }))
        .register_uri_scheme_protocol("mf-asset", |ctx, request| {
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
            app.manage(state.clone());

            let settings = state.store.settings();
            let launch_paths: Vec<String> = std::env::args()
                .skip(1)
                .filter(|a| !a.starts_with('-'))
                .collect();
            let restore_session = launch_paths.is_empty();
            let label = "main";
            state.windows.lock().insert(
                label.into(),
                app_state::WindowCtx {
                    label: label.into(),
                    root: None,
                    scan_options: scanner::ScanOptions {
                        show_all_files: settings.show_all_files,
                        show_hidden_files: settings.show_hidden_files,
                    },
                    tree_paths: Default::default(),
                    watched_files: Default::default(),
                    ready: false,
                    pending_paths: launch_paths,
                    restore_session,
                    allow_close: false,
                    watcher: None,
                    extra_watcher: None,
                },
            );

            menu::rebuild_menu(app.handle(), &state).ok();

            if let Some(win) = app.get_webview_window(label) {
                windows::show_window(&win, &state, &settings.theme);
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
            commands::mf_open_workspace,
            commands::mf_refresh_workspace,
            commands::mf_close_workspace,
            commands::mf_watch_files,
            commands::mf_search,
            commands::mf_list_headings,
            commands::mf_open_external,
            commands::mf_read_legal,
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
                #[cfg(target_os = "macos")]
                tauri::RunEvent::ExitRequested { api, code: None, .. } => {
                    if !*app.state::<SharedState>().quitting.lock() {
                        api.prevent_exit();
                    }
                }
                #[cfg(target_os = "macos")]
                tauri::RunEvent::Reopen { .. } => {
                    if app.webview_windows().is_empty() {
                        let state = app.state::<SharedState>();
                        let _ = tauri::async_runtime::block_on(windows::create_window(&app, &state, vec![], false));
                    }
                }
                _ => {}
            }
        });
}