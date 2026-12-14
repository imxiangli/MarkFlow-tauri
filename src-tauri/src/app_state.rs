use crate::scanner::{ScanOptions, TreeNode};
use crate::store::{SessionState, Store};
use crate::watcher::{FileWatcher, TreeWatcher};
use parking_lot::{Mutex, RwLock};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};

#[derive(Default)]
pub struct WindowCtx {
    /// Normalized workspace assigned to this window, including one still opening.
    pub workspace_key: Option<PathBuf>,
    pub root: Option<String>,
    pub scan_options: Arc<RwLock<ScanOptions>>,
    pub tree_paths: HashSet<String>,
    pub ready: bool,
    pub pending_paths: Vec<String>,
    pub pending_menu_commands: Vec<String>,
    pub session: Option<SessionState>,
    pub allow_close: bool,
    pub watcher: Option<TreeWatcher>,
    pub file_watcher: Option<FileWatcher>,
    pub file_sessions: Arc<crate::largefile::Sessions>,
}

impl WindowCtx {
    pub fn mark_ready(&mut self) -> (Vec<String>, Vec<String>) {
        self.ready = true;
        (
            std::mem::take(&mut self.pending_paths),
            std::mem::take(&mut self.pending_menu_commands),
        )
    }
}

pub struct AppState {
    pub store: Store,
    pub app_data: PathBuf,
    pub backups_dir: PathBuf,
    pub windows: Mutex<std::collections::HashMap<String, WindowCtx>>,
    pub first_window_claimed: Mutex<bool>,
    /// Some while quitting, in the order windows confirmed closing.
    pub quitting: Mutex<Option<Vec<SessionState>>>,
    pub last_focused: Mutex<Option<String>>,
}

impl AppState {
    pub fn new(app: &AppHandle) -> Self {
        let app_data = app.path().app_data_dir().expect("app data dir");
        let backups_dir = app_data.join("backups");
        crate::backups::load_startup_backups(&backups_dir);
        Self {
            store: Store::new(app_data.clone()),
            backups_dir,
            app_data,
            windows: Mutex::new(std::collections::HashMap::new()),
            first_window_claimed: Mutex::new(false),
            quitting: Mutex::new(None),
            last_focused: Mutex::new(None),
        }
    }

    pub fn norm_path(p: &str) -> String {
        let path = std::fs::canonicalize(p).unwrap_or_else(|_| PathBuf::from(p));
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        {
            path.to_string_lossy().to_lowercase()
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            path.to_string_lossy().to_string()
        }
    }

    pub fn with_window<F, R>(&self, label: &str, f: F) -> Result<R, String>
    where
        F: FnOnce(&mut WindowCtx) -> R,
    {
        let mut map = self.windows.lock();
        let ctx = map.get_mut(label).ok_or("Unknown window")?;
        Ok(f(ctx))
    }
}

pub fn window_from_call(app: &AppHandle, label: Option<String>) -> Result<WebviewWindow, String> {
    if let Some(l) = label {
        return app.get_webview_window(&l).ok_or("Unknown window".into());
    }
    if let Some(w) = app.webview_windows().values().next() {
        return Ok(w.clone());
    }
    Err("No window".into())
}

pub fn broadcast(app: &AppHandle, event: &str, payload: impl serde::Serialize) {
    // Emitter::emit already broadcasts to every window.
    let _ = app.emit(event, &payload);
}

pub fn emit_to(app: &AppHandle, label: &str, event: &str, payload: impl serde::Serialize) {
    let payload = serde_json::to_value(payload).unwrap_or(serde_json::Value::Null);
    let _ = app.emit_to(label, event, payload);
}

pub type SharedState = Arc<AppState>;

pub fn tree_paths_from(node: &TreeNode) -> HashSet<String> {
    let mut out = HashSet::new();
    fn walk(n: &TreeNode, out: &mut HashSet<String>) {
        out.insert(AppState::norm_path(&n.path));
        if let Some(c) = &n.children {
            for ch in c {
                walk(ch, out);
            }
        }
    }
    walk(node, &mut out);
    out
}
