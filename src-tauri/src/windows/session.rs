//! A session belongs to a window. During Quit the windows are closed one at a
//! time, so include already confirmed windows in every subsequent snapshot.
use super::routing::reserve_window;
use crate::app_state::{AppState, WindowCtx};
use crate::store::{SessionState, Store};
use std::collections::HashMap;

type Windows = HashMap<String, WindowCtx>;

/// Reserve all owners before any WebView can claim backups or receive a file.
/// The first window is the previously focused one (or a fresh blank window).
pub fn reserve(
    windows: &mut Windows,
    store: &Store,
    main: Option<&str>,
    launch_paths: bool,
) -> Vec<String> {
    let mut sessions = if !launch_paths && store.settings().restore_session {
        store.sessions().into_iter()
    } else {
        Vec::new().into_iter()
    };
    let context = |session: Option<SessionState>| {
        let workspace_key = session
            .as_ref()
            .and_then(|s| s.root.as_deref())
            .map(|root| AppState::norm_path(root).into());
        WindowCtx {
            session,
            workspace_key,
            ..Default::default()
        }
    };
    let mut create = Vec::new();
    let first = context(sessions.next());
    if let Some(label) = main {
        windows.insert(label.into(), first);
    } else {
        create.push(reserve_window(windows, first));
    }
    for session in sessions {
        create.push(reserve_window(windows, context(Some(session))));
    }
    create
}

fn snapshot(
    windows: &Windows,
    closed: &[SessionState],
    focused: Option<&str>,
) -> Vec<SessionState> {
    let mut sessions = closed.to_vec();
    let mut live: Vec<_> = windows.iter().collect();
    live.sort_by_key(|(label, _)| (Some(label.as_str()) != focused, *label));
    sessions.extend(live.into_iter().filter_map(|(_, w)| w.session.clone()));
    // Welcome windows have no documents to restore. An empty list still
    // replaces the old session when the user explicitly closed every tab.
    sessions.retain(|s| s.root.is_some() || !s.files.is_empty() || !s.tabs.is_empty());
    sessions
}

impl AppState {
    pub fn save_session(&self, label: &str, session: SessionState) -> Result<(), String> {
        let quitting = self.quitting.lock();
        let focused = self.last_focused.lock().clone();
        let sessions = {
            let mut windows = self.windows.lock();
            let ctx = windows.get_mut(label).ok_or("Unknown window")?;
            ctx.session = Some(session);
            snapshot(
                &windows,
                quitting.as_deref().unwrap_or_default(),
                focused.as_deref(),
            )
        };
        self.store.set_sessions(sessions).map_err(|e| e.to_string())
    }

    pub fn remove_window(&self, label: &str) {
        let mut quitting = self.quitting.lock();
        let focused = self.last_focused.lock().clone();
        let mut windows = self.windows.lock();
        let Some(mut closed) = windows.remove(label) else {
            return;
        };
        // A normal close with other windows open removes that window from
        // the session. Closing the last one preserves it for Dock reopen.
        let remaining = if let Some(confirmed) = quitting.as_mut() {
            confirmed.extend(closed.session.take());
            None
        } else if !windows.is_empty() {
            Some(snapshot(&windows, &[], focused.as_deref()))
        } else {
            None
        };
        drop(windows);
        if let Some(sessions) = remaining {
            if let Err(err) = self.store.set_sessions(sessions) {
                eprintln!("Cannot persist remaining windows: {err}");
            }
        }
        drop(quitting);
        // Watchers may call back into the window map while being stopped.
        drop(closed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::Path;

    fn state(dir: &Path) -> AppState {
        AppState {
            store: Store::new(dir.into()),
            app_data: dir.into(),
            backups_dir: dir.join("backups"),
            windows: Default::default(),
            first_window_claimed: Default::default(),
            quitting: Default::default(),
            last_focused: Default::default(),
        }
    }

    fn session(file: &str) -> SessionState {
        serde_json::from_value(json!({
            "files": [file], "active": file, "activeTab": 0,
            "tabs": [{"path": file, "previewTop": 481}]
        }))
        .unwrap()
    }

    #[test]
    fn closing_last_window_and_reopening_from_dock_preserves_tabs_until_explicitly_closed() {
        let dir = tempfile::tempdir().unwrap();
        let app = state(dir.path());
        reserve(&mut app.windows.lock(), &app.store, Some("main"), false);
        app.save_session("main", session("a.md")).unwrap();
        app.remove_window("main");
        let labels = reserve(&mut app.windows.lock(), &app.store, None, false);
        assert_eq!(labels.len(), 1);
        let label = &labels[0];
        assert_eq!(
            app.windows.lock()[label].session.as_ref().unwrap().files,
            ["a.md"]
        );
        app.save_session(label, SessionState::default()).unwrap();
        app.remove_window(label);
        assert!(Store::new(dir.path().into()).sessions().is_empty());
    }

    #[test]
    fn quitting_keeps_all_workspaces_including_the_first_to_close_and_skips_welcome() {
        let dir = tempfile::tempdir().unwrap();
        let app = state(dir.path());
        for label in ["main", "notes", "empty"] {
            app.windows
                .lock()
                .insert(label.into(), WindowCtx::default());
        }
        app.save_session("main", session("old.md")).unwrap();
        *app.last_focused.lock() = Some("notes".into());
        *app.quitting.lock() = Some(Vec::new());
        let mut notes = session("notes/a.md");
        notes.root = Some("notes".into());
        app.save_session("notes", notes).unwrap();
        app.remove_window("notes");
        app.save_session("main", session("saved-as.md")).unwrap();
        app.remove_window("main");
        app.save_session("empty", SessionState::default()).unwrap();
        app.remove_window("empty");

        let store = Store::new(dir.path().into());
        let mut windows = Windows::new();
        let more = reserve(&mut windows, &store, Some("main"), false);
        assert_eq!(more.len(), 1);
        let first = windows["main"].session.as_ref().unwrap();
        assert_eq!(first.root.as_deref(), Some("notes"));
        assert_eq!(first.files, ["notes/a.md"]);
        assert_eq!(first.tabs[0].details["previewTop"], 481);
        assert_eq!(
            windows[&more[0]].session.as_ref().unwrap().files,
            ["saved-as.md"]
        );
    }

    #[test]
    fn closing_one_window_does_not_replace_a_still_open_window() {
        let dir = tempfile::tempdir().unwrap();
        let app = state(dir.path());
        for label in ["main", "second"] {
            app.windows
                .lock()
                .insert(label.into(), WindowCtx::default());
            app.save_session(label, session(label)).unwrap();
        }
        app.remove_window("second");
        let saved = Store::new(dir.path().into()).sessions();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].files, ["main"]);
    }

    #[test]
    fn explicit_launch_paths_and_restore_opt_out_start_fresh() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().into());
        store
            .set_sessions(vec![session("a.md"), session("b.md")])
            .unwrap();
        let mut windows = Windows::new();
        assert!(reserve(&mut windows, &store, Some("main"), true).is_empty());
        assert!(windows["main"].session.is_none());
        store.set_settings(json!({"restoreSession": false}));
        windows.clear();
        let labels = reserve(&mut windows, &store, None, false);
        assert_eq!(labels.len(), 1);
        assert!(windows[&labels[0]].session.is_none());
    }
}
