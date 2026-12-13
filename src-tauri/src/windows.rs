use crate::app_state::{emit_to, tree_paths_from, AppState, SharedState, WindowCtx};
use crate::scanner::{is_ignored_name, is_markdown_file, scan_folder, ScanOptions};
use crate::watcher::{watch_tree, TreeChange};
use std::collections::HashSet;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};

/// Traffic lights follow the window appearance. A light UI on a dark system
/// otherwise keeps the dark-mode inactive buttons.
pub fn apply_saved_theme(win: &WebviewWindow, theme: &str) {
    let theme = match theme {
        "light" => Some(tauri::Theme::Light),
        "dark" => Some(tauri::Theme::Dark),
        _ => None,
    };
    if let Some(theme) = theme {
        let _ = win.set_theme(Some(theme));
    }
}

pub async fn create_window(
    app: &AppHandle,
    state: &SharedState,
    paths: Vec<String>,
    restore_session: bool,
) -> Result<(), String> {
    let label = format!("win-{}", uuid::Uuid::new_v4());
    let settings = state.store.settings();
    let ws = state.store.window_state();
    let mut builder = WebviewWindowBuilder::new(app, &label, WebviewUrl::App("index.html".into()))
        .title("MarkFlow")
        .inner_size(ws.width, ws.height)
        .min_inner_size(640.0, 420.0)
        .visible(false);

    #[cfg(target_os = "macos")]
    {
        // Match the Electron hiddenInset chrome: traffic lights sit inside the custom title bar.
        builder = builder
            .title_bar_style(tauri::TitleBarStyle::Overlay)
            .hidden_title(true);
    }

    let win = builder.build().map_err(|e| e.to_string())?;
    state.windows.lock().insert(
        label.clone(),
        WindowCtx {
            label: label.clone(),
            root: None,
            scan_options: ScanOptions {
                show_all_files: settings.show_all_files,
                show_hidden_files: settings.show_hidden_files,
            },
            tree_paths: HashSet::new(),
            watched_files: HashSet::new(),
            ready: false,
            pending_paths: paths,
            restore_session,
            allow_close: false,
            watcher: None,
            extra_watcher: None,
        },
    );

    show_window(&win, state, &settings.theme);
    Ok(())
}

pub fn show_window(win: &WebviewWindow, state: &SharedState, theme: &str) {
    let app = win.app_handle().clone();
    let label = win.label().to_string();
    let state = state.clone();
    #[cfg(target_os = "macos")]
    let win_for_lights = win.clone();
    win.on_window_event(move |event| match event {
        WindowEvent::Focused(true) => {
            *state.last_focused.lock() = Some(label.clone());
        }
        #[cfg(target_os = "macos")]
        WindowEvent::Resized(_) => crate::traffic_lights::position(&win_for_lights),
        WindowEvent::CloseRequested { api, .. } => {
            if let Ok(true) = state.with_window(&label, |ctx| ctx.ready && !ctx.allow_close) {
                api.prevent_close();
                let _ = app.emit_to(&label, "mf:before-close", ());
            }
        }
        WindowEvent::Destroyed => {
            state.windows.lock().remove(&label);
            let mut focused = state.last_focused.lock();
            if focused.as_deref() == Some(&label) {
                *focused = None;
            }
            drop(focused);
            if *state.quitting.lock() && !state.windows.lock().is_empty() {
                close_next_window(&app, &state);
            }
        }
        _ => {}
    });

    apply_saved_theme(win, theme);
    let _ = win.show();
    #[cfg(target_os = "macos")]
    {
        // Additional windows can be created on an async worker.
        let window = win.clone();
        let _ = win.run_on_main_thread(move || crate::traffic_lights::position_now_and_soon(&window));
    }
}

// Ask one window at a time. Cancelling its prompt or Save As stops the quit.
pub fn request_quit(app: &AppHandle, state: &SharedState) {
    if std::mem::replace(&mut *state.quitting.lock(), true) {
        return;
    }
    if state.windows.lock().is_empty() {
        app.exit(0);
    } else {
        close_next_window(app, state);
    }
}

fn close_next_window(app: &AppHandle, state: &SharedState) {
    if let Some(win) = app.get_webview_window(&get_target_label(state)) {
        let _ = win.set_focus();
        if win.close().is_ok() {
            return;
        }
    }
    *state.quitting.lock() = false;
}

pub async fn open_paths(app: &AppHandle, state: &SharedState, paths: Vec<String>) -> Result<(), String> {
    let mut files = Vec::new();
    let mut folders = Vec::new();
    for p in paths {
        if let Ok(m) = std::fs::metadata(&p) {
            if m.is_dir() {
                folders.push(p);
            } else if m.is_file() {
                files.push(p);
            }
        }
    }
    for folder in folders {
        let existing_label = {
            let guard = state.windows.lock();
            guard
                .values()
                .find(|c| {
                    c.root
                        .as_ref()
                        .map(|r| AppState::norm_path(r) == AppState::norm_path(&folder))
                        .unwrap_or(false)
                })
                .map(|c| c.label.clone())
        };
        if let Some(label) = existing_label {
            if let Some(w) = app.get_webview_window(&label) {
                let _ = w.set_focus();
            }
            continue;
        }
        deliver_paths(app, state, &get_target_label(state), vec![folder]).await?;
    }
    if !files.is_empty() {
        deliver_paths(app, state, &get_target_label(state), files).await?;
    }
    Ok(())
}

fn get_target_label(state: &SharedState) -> String {
    if let Some(l) = state.last_focused.lock().clone() {
        return l;
    }
    state.windows.lock().keys().next().cloned().unwrap_or_else(|| "main".into())
}

async fn deliver_paths(app: &AppHandle, state: &SharedState, label: &str, paths: Vec<String>) -> Result<(), String> {
    if paths.is_empty() {
        return Ok(());
    }
    let ready = state.with_window(label, |ctx| {
        if ctx.ready {
            true
        } else {
            ctx.pending_paths.extend(paths.clone());
            false
        }
    })?;
    if ready {
        emit_to(app, label, "mf:open-paths", paths);
    }
    if let Some(w) = app.get_webview_window(label) {
        let _ = w.set_focus();
    }
    Ok(())
}

pub fn on_tree_change(app: &AppHandle, state: &SharedState, label: &str, change: TreeChange) {
    let norm = AppState::norm_path(&change.path);
    let (in_tree, options, watched) = {
        let guard = state.windows.lock();
        let Some(ctx) = guard.get(label) else { return };
        (
            ctx.tree_paths.contains(&norm),
            ctx.scan_options.clone(),
            ctx.watched_files.iter().any(|p| AppState::norm_path(p) == norm),
        )
    };
    if watched {
        let kind = if change.exists { "change" } else { "unlink" };
        let _ = emit_to(app, label, "mf:file-changed", (&change.path, kind));
    }
    // A save of a file already in the tree must not rescan. Cargo writing `target/`
    // otherwise schedules a full walk for every file and the window stops responding.
    let name = std::path::Path::new(&change.path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    if change.exists {
        let shown = options.show_all_files || (!change.is_dir && is_markdown_file(name));
        if !in_tree && shown {
            schedule_tree_refresh(app, state, label);
        }
    } else if in_tree {
        schedule_tree_refresh(app, state, label);
    }
}

struct RefreshSlot {
    gen: u64,
    running: bool,
}

fn refresh_slots() -> &'static std::sync::Mutex<std::collections::HashMap<String, RefreshSlot>> {
    static SLOTS: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, RefreshSlot>>> =
        std::sync::OnceLock::new();
    SLOTS.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

pub fn schedule_tree_refresh(app: &AppHandle, state: &SharedState, label: &str) {
    {
        let mut slots = refresh_slots().lock().unwrap();
        let slot = slots.entry(label.to_string()).or_insert(RefreshSlot { gen: 0, running: false });
        slot.gen = slot.gen.wrapping_add(1);
        if slot.running {
            return;
        }
        slot.running = true;
    }
    let app = app.clone();
    let state = state.clone();
    let label = label.to_string();
    std::thread::spawn(move || {
        loop {
            let gen = refresh_slots().lock().unwrap().get(&label).map(|s| s.gen).unwrap_or(0);
            std::thread::sleep(std::time::Duration::from_millis(250));
            if refresh_slots().lock().unwrap().get(&label).map(|s| s.gen) != Some(gen) {
                continue;
            }
            let root = state.windows.lock().get(&label).and_then(|c| c.root.clone());
            let options = state.windows.lock().get(&label).map(|c| c.scan_options.clone());
            if let (Some(root), Some(options)) = (root, options) {
                if let Ok(tree) = scan_folder(&root, &options) {
                    let _ = state.with_window(&label, |ctx| {
                        ctx.tree_paths = tree_paths_from(&tree);
                    });
                    let _ = emit_to(&app, &label, "mf:tree-changed", tree);
                }
            }
            let mut slots = refresh_slots().lock().unwrap();
            if let Some(slot) = slots.get_mut(&label) {
                if slot.gen != gen {
                    continue;
                }
                slot.running = false;
            }
            break;
        }
    });
}

pub fn attach_workspace_watcher(app: &AppHandle, state: &SharedState, label: &str, root: &str, options: &ScanOptions) {
    let app2 = app.clone();
    let state2 = state.clone();
    let label2 = label.to_string();
    let root2 = root.to_string();
    let opt = options.clone();
    let app3 = app.clone();
    let state3 = state.clone();
    let label3 = label.to_string();
    let watcher = watch_tree(
        &root2,
        move |name| is_ignored_name(name, &opt),
        move |change| on_tree_change(&app2, &state2, &label2, change),
        move || schedule_tree_refresh(&app3, &state3, &label3),
    );
    let _ = state.with_window(label, |ctx| {
        ctx.watcher = Some(watcher);
    });
}