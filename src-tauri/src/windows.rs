mod routing;
pub mod session;

use crate::app_state::{emit_to, tree_paths_from, AppState, SharedState, WindowCtx};
use crate::scanner::{is_markdown_file, scan_folder, ScanOptions, TreeNode};
use crate::watcher::{watch_tree, TreeChange};
use parking_lot::RwLock;
use std::sync::Arc;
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
) -> Result<(), String> {
    let workspace_key = paths
        .iter()
        .find(|p| std::path::Path::new(p).is_dir())
        .map(|p| AppState::norm_path(p).into());
    let label = routing::reserve_window(
        &mut state.windows.lock(),
        WindowCtx {
            workspace_key,
            pending_paths: paths,
            ..Default::default()
        },
    );
    build_window(app, state, &label)
}

// Dock and second-instance requests can arrive before a reserved window is visible.
pub fn reopen(app: &AppHandle) {
    let Some(state) = app.try_state::<SharedState>() else { return };
    let labels = {
        let mut windows = state.windows.lock();
        if !windows.is_empty() {
            return;
        }
        session::reserve(&mut windows, &state.store, None, false)
    };
    let primary = labels[0].clone();
    build_restored_windows(app, &state, labels, primary);
}

pub fn build_restored_windows(app: &AppHandle, state: &SharedState, labels: Vec<String>, primary: String) {
    if labels.is_empty() {
        return;
    }
    let app = app.clone();
    let state = state.clone();
    tauri::async_runtime::spawn_blocking(move || {
        for label in labels {
            if let Err(err) = build_window(&app, &state, &label) {
                eprintln!("Failed to open window: {err}");
            }
        }
        if let Some(win) = app.get_webview_window(&primary) {
            let _ = win.set_focus();
        }
    });
}

pub fn dispatch_menu_command(app: &AppHandle, state: &SharedState, command: &str) {
    let focused = state.last_focused.lock().clone();
    let action = routing::route_menu_command(&mut state.windows.lock(), focused.as_deref(), command);
    match action {
        Some(routing::MenuAction::Create(label)) => build_restored_windows(app, state, vec![label.clone()], label),
        Some(routing::MenuAction::Send(label)) => emit_menu_command(app, &label, command),
        None => {}
    }
}

pub fn emit_menu_command(app: &AppHandle, label: &str, command: &str) {
    let _ = app.emit_to(label, "mf:menu-command", (command, ()));
}

fn build_window(app: &AppHandle, state: &SharedState, label: &str) -> Result<(), String> {
    let settings = state.store.settings();
    let ws = state.store.window_state();
    let mut builder = WebviewWindowBuilder::new(app, label, WebviewUrl::App("index.html".into()))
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

    let win = builder.build().map_err(|err| {
        state.windows.lock().remove(label);
        err.to_string()
    })?;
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
            state.remove_window(&label);
            let mut focused = state.last_focused.lock();
            if focused.as_deref() == Some(&label) {
                *focused = None;
            }
            drop(focused);
            if state.quitting.lock().is_some() && !state.windows.lock().is_empty() {
                close_next_window(&app, &state);
            } else {
                crate::updater_ext::restart_if_idle(&app);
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
    {
        let mut quitting = state.quitting.lock();
        if quitting.is_some() {
            return;
        }
        *quitting = Some(Vec::new());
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
    crate::updater_ext::cancel_install(app);
    *state.quitting.lock() = None;
}

pub fn open_paths(
    app: &AppHandle,
    state: &SharedState,
    paths: Vec<String>,
    source: Option<&str>,
) -> Result<(), String> {
    let request = routing::OpenRequest::from_paths(paths);
    // A stale item on the welcome page still needs an error in the calling window.
    let mut result = if source.is_some() && !request.unavailable.is_empty() {
        Err(request.unavailable.join("\n"))
    } else {
        Ok(())
    };
    let preferred = source
        .map(str::to_owned)
        .unwrap_or_else(|| get_target_label(state));
    let plan = request.route(&mut state.windows.lock(), &preferred);
    // Building, emitting and focusing can call back into window state. Never
    // hold the window lock across these operations.
    for label in plan.create {
        if let Err(err) = build_window(app, state, &label) {
            result = Err(err);
        }
    }
    for (label, paths) in plan.send {
        emit_to(app, &label, "mf:open-paths", paths);
    }
    for (label, folder) in plan.reveal {
        emit_to(app, &label, "mf:reveal-folder", folder);
    }
    if let Some(win) = plan.focus.and_then(|label| app.get_webview_window(&label)) {
        if win.is_minimized().unwrap_or(false) {
            let _ = win.unminimize();
        }
        let _ = win.show();
        let _ = win.set_focus();
    }
    result
}

fn get_target_label(state: &SharedState) -> String {
    if let Some(l) = state.last_focused.lock().clone() {
        return l;
    }
    state.windows.lock().keys().next().cloned().unwrap_or_else(|| "main".into())
}

pub fn on_tree_change(app: &AppHandle, state: &SharedState, label: &str, change: TreeChange) {
    let norm = AppState::norm_path(&change.path);
    let (in_tree, options) = {
        let guard = state.windows.lock();
        let Some(ctx) = guard.get(label) else { return };
        let options = ctx.scan_options.read().clone();
        (ctx.tree_paths.contains(&norm), options)
    };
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

// Manual refreshes update the live filter. Filesystem events use it as-is.
pub fn refresh_workspace_tree(
    state: &SharedState,
    label: &str,
    new_options: Option<ScanOptions>,
) -> Result<Option<TreeNode>, String> {
    let snapshot = state.with_window(label, |ctx| {
        if let Some(options) = new_options {
            *ctx.scan_options.write() = options;
        }
        ctx.root.clone().map(|root| (root, ctx.scan_options.read().clone()))
    })?;
    let Some((root, options)) = snapshot else { return Ok(None) };
    let tree = scan_folder(&root, &options)?;
    let paths = tree_paths_from(&tree);
    state.with_window(label, |ctx| {
        // A settings change or workspace switch can finish before this scan.
        if ctx.root.as_ref() != Some(&root) || *ctx.scan_options.read() != options {
            return None;
        }
        ctx.tree_paths = paths;
        Some(tree)
    })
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
            if let Ok(Some(tree)) = refresh_workspace_tree(&state, &label, None) {
                emit_to(&app, &label, "mf:tree-changed", tree);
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

pub fn attach_workspace_watcher(
    app: &AppHandle,
    state: &SharedState,
    label: &str,
    root: &str,
    options: Arc<RwLock<ScanOptions>>,
) {
    let app2 = app.clone();
    let state2 = state.clone();
    let label2 = label.to_string();
    let app3 = app.clone();
    let state3 = state.clone();
    let label3 = label.to_string();
    let watcher = watch_tree(
        root,
        options,
        move |change| on_tree_change(&app2, &state2, &label2, change),
        move || schedule_tree_refresh(&app3, &state3, &label3),
    );
    let _ = state.with_window(label, |ctx| {
        ctx.watcher = Some(watcher);
    });
}
