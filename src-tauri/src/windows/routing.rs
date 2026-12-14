//! Decide ownership before sending any events. In particular, a folder already
//! belongs to its window while the WebView is starting or scanning the tree.
use crate::app_state::{AppState, WindowCtx};
use std::collections::HashMap;
use std::path::PathBuf;

type Windows = HashMap<String, WindowCtx>;

pub(super) fn reserve_window(windows: &mut Windows, ctx: WindowCtx) -> String {
    let label = format!("win-{}", uuid::Uuid::new_v4());
    windows.insert(label.clone(), ctx);
    label
}

pub(super) enum MenuAction {
    Create(String),
    Send(String),
}

/// Reserve the first window and queue the command under the same lock. A second
/// click can then find that window even before the native WebView exists.
pub(super) fn route_menu_command(
    windows: &mut Windows,
    focused: Option<&str>,
    command: &str,
) -> Option<MenuAction> {
    let target = windows
        .iter_mut()
        .filter(|(_, ctx)| !ctx.allow_close)
        .max_by_key(|(label, _)| Some(label.as_str()) == focused);
    if let Some((label, ctx)) = target {
        if ctx.ready {
            return Some(MenuAction::Send(label.clone()));
        }
        ctx.pending_menu_commands.push(command.into());
        return None;
    }

    // Only commands that can start without an existing document reopen the app.
    if !matches!(
        command,
        "new-file" | "open-file" | "open-folder" | "markdown-guide"
    ) {
        return None;
    }
    let ctx = WindowCtx {
        pending_menu_commands: vec![command.into()],
        ..WindowCtx::default()
    };
    Some(MenuAction::Create(reserve_window(windows, ctx)))
}

#[derive(Default)]
pub(super) struct OpenRequest {
    folders: Vec<(String, PathBuf)>,
    files: Vec<(String, PathBuf)>,
    pub unavailable: Vec<String>,
}

#[derive(Default)]
pub(super) struct OpenPlan {
    pub create: Vec<String>,
    pub send: Vec<(String, Vec<String>)>,
    /// Folders that a ready window already owns: (window, folder). The window
    /// keeps its tree but must still show the folder, or the click looks dead.
    pub reveal: Vec<(String, String)>,
    pub focus: Option<String>,
}

impl OpenRequest {
    // Do filesystem work outside the window lock. Keep the original spelling
    // for the editor and use normalized components only for matching.
    pub fn from_paths(paths: Vec<String>) -> Self {
        let mut request = Self::default();
        for path in paths {
            let Ok(meta) = std::fs::metadata(&path) else {
                request.unavailable.push(path);
                continue;
            };
            let key = PathBuf::from(AppState::norm_path(&path));
            if meta.is_dir() {
                request.folders.push((path, key));
            } else if meta.is_file() {
                request.files.push((path, key));
            }
        }
        request
    }

    pub fn route(self, windows: &mut Windows, preferred: &str) -> OpenPlan {
        let mut plan = OpenPlan::default();
        let mut fallback = windows
            .get_key_value(preferred)
            .or_else(|| windows.iter().next())
            .map(|(label, _)| label.clone());

        for (folder, key) in self.folders {
            if let Some((label, w)) = windows
                .iter()
                .find(|(_, w)| w.workspace_key.as_ref() == Some(&key))
            {
                // The folder is already open. Leave its tree and selection alone,
                // but let a ready window bring the sidebar forward. A window that
                // is still starting restores or opens it by itself.
                if w.ready {
                    plan.reveal.push((label.clone(), folder));
                }
                plan.focus = Some(label.clone());
                fallback = Some(label.clone());
                continue;
            }
            let label = windows
                .iter()
                .filter(|(_, w)| w.workspace_key.is_none())
                .max_by_key(|(label, _)| label.as_str() == preferred)
                .map(|(label, _)| label.clone())
                .unwrap_or_else(|| plan.reserve(windows));
            let window = windows.get_mut(&label).unwrap();
            window.workspace_key = Some(key);
            plan.deliver(window, &label, folder);
            fallback = Some(label);
        }

        for (file, key) in self.files {
            // The deepest containing workspace owns a file. Path::starts_with
            // matches whole components, so "notes" never owns "notes-old".
            let owner = windows
                .iter()
                .filter_map(|(label, w)| {
                    let root = w.workspace_key.as_ref()?;
                    key.starts_with(root).then_some((
                        root.components().count(),
                        label == preferred,
                        label,
                    ))
                })
                .max()
                .map(|(_, _, label)| label.clone());
            let label = owner.unwrap_or_else(|| {
                fallback
                    .get_or_insert_with(|| plan.reserve(windows))
                    .clone()
            });
            plan.deliver(windows.get_mut(&label).unwrap(), &label, file);
        }
        plan
    }
}

impl OpenPlan {
    fn reserve(&mut self, windows: &mut Windows) -> String {
        let label = reserve_window(windows, WindowCtx::default());
        self.create.push(label.clone());
        label
    }

    fn deliver(&mut self, window: &mut WindowCtx, label: &str, path: String) {
        self.focus = Some(label.to_string());
        if !window.ready {
            window.pending_paths.push(path);
        } else if let Some((_, paths)) = self.send.iter_mut().find(|(l, _)| l == label) {
            paths.push(path);
        } else {
            self.send.push((label.to_string(), vec![path]));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(root: Option<&str>) -> WindowCtx {
        WindowCtx {
            workspace_key: root.map(PathBuf::from),
            root: root.map(str::to_owned),
            ready: true,
            ..WindowCtx::default()
        }
    }

    fn request(folders: &[&str], files: &[&str]) -> OpenRequest {
        let paths = |items: &[&str]| {
            items
                .iter()
                .map(|&p| (p.to_string(), PathBuf::from(p)))
                .collect()
        };
        OpenRequest {
            folders: paths(folders),
            files: paths(files),
            ..Default::default()
        }
    }

    #[test]
    fn sends_only_to_owner_even_when_another_window_has_focus() {
        let mut windows = Windows::from([
            ("a".into(), window(Some("notes"))),
            ("b".into(), window(Some("other"))),
        ]);
        let plan = request(&[], &["notes/doc.md"]).route(&mut windows, "b");
        assert_eq!(plan.send, [("a".into(), vec!["notes/doc.md".to_string()])]);
        assert_eq!(plan.focus.as_deref(), Some("a"));
        assert!(plan.create.is_empty());

        let plan = request(&["notes"], &[]).route(&mut windows, "b");
        assert!(plan.send.is_empty() && plan.create.is_empty());
        assert_eq!(plan.focus.as_deref(), Some("a"));
        // The owner is told to show the folder, so the click is never silent.
        assert_eq!(plan.reveal, [("a".into(), "notes".to_string())]);
    }

    #[test]
    fn already_open_folder_is_not_revealed_in_a_window_that_is_still_starting() {
        let mut starting = window(Some("notes"));
        starting.ready = false;
        let mut windows = Windows::from([("a".into(), starting)]);
        let plan = request(&["notes"], &[]).route(&mut windows, "a");
        assert!(plan.reveal.is_empty() && plan.send.is_empty() && plan.create.is_empty());
        assert_eq!(plan.focus.as_deref(), Some("a"));
    }

    #[test]
    fn groups_files_by_deepest_workspace_and_matches_whole_components() {
        let mut windows = Windows::from([
            ("a".into(), window(Some("notes"))),
            ("nested".into(), window(Some("notes/sub"))),
            ("b".into(), window(Some("other"))),
        ]);
        let plan = request(
            &[],
            &[
                "notes/sub/1.md",
                "notes-old/2.md",
                "notes/3.md",
                "other/4.md",
            ],
        )
        .route(&mut windows, "b");
        let groups: HashMap<_, _> = plan.send.into_iter().collect();
        assert_eq!(groups["nested"], ["notes/sub/1.md"]);
        assert_eq!(groups["a"], ["notes/3.md"]);
        assert_eq!(groups["b"], ["notes-old/2.md", "other/4.md"]);
        assert_eq!(plan.focus.as_deref(), Some("b"));
    }

    #[test]
    fn reserves_empty_window_once_and_queues_new_windows_until_ready() {
        let mut windows = Windows::from([
            ("a".into(), window(Some("A"))),
            ("b".into(), window(Some("B"))),
            ("empty".into(), window(None)),
        ]);
        let plan = request(&["C", "D", "C"], &["D/1.md", "C/2.md"]).route(&mut windows, "b");
        assert_eq!(windows["a"].root.as_deref(), Some("A"));
        assert_eq!(windows["b"].root.as_deref(), Some("B"));
        assert_eq!(
            plan.send,
            [("empty".into(), vec!["C".to_string(), "C/2.md".to_string()])]
        );
        assert_eq!(plan.create.len(), 1);
        let new = &plan.create[0];
        assert_eq!(windows[new].pending_paths, ["D", "D/1.md"]);

        // Neither C's scan nor D's initial WebView load has completed.
        let again = request(&["C", "D"], &["D/3.md"]).route(&mut windows, "a");
        assert!(again.create.is_empty() && again.send.is_empty());
        assert_eq!(windows[new].pending_paths, ["D", "D/1.md", "D/3.md"]);
        assert_eq!(again.focus.as_ref(), Some(new));
    }

    #[test]
    fn no_windows_creates_one_for_standalone_files() {
        let mut windows = Windows::new();
        let plan = request(&[], &["1.md", "2.md"]).route(&mut windows, "main");
        assert_eq!(plan.create.len(), 1);
        assert!(plan.send.is_empty());
        assert_eq!(windows[&plan.create[0]].pending_paths, ["1.md", "2.md"]);
    }

    #[test]
    fn real_paths_resolve_aliases_before_matching() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir(root.join("sub")).unwrap();
        let file = root.join("sub/../note.md");
        std::fs::write(&file, "test").unwrap();
        let spelling = file.to_str().unwrap().to_owned();
        let mut windows = Windows::from([
            (
                "a".into(),
                window(Some(&AppState::norm_path(root.to_str().unwrap()))),
            ),
            ("b".into(), window(None)),
        ]);
        let plan = OpenRequest::from_paths(vec![
            root.join("sub/..").to_str().unwrap().to_owned(),
            spelling.clone(),
        ])
        .route(&mut windows, "b");
        assert_eq!(plan.send, [("a".into(), vec![spelling])]);
        assert!(plan.create.is_empty());
    }

    #[test]
    fn menu_reopens_one_window_and_delivers_once_when_ready() {
        for command in ["new-file", "open-file", "open-folder", "markdown-guide"] {
            let mut windows = Windows::new();
            let Some(MenuAction::Create(label)) = route_menu_command(&mut windows, None, command)
            else {
                panic!("expected a window for {command}");
            };
            assert_eq!(windows.len(), 1);
            let ctx = windows.get_mut(&label).unwrap();
            assert!(!ctx.ready && ctx.session.is_none());
            assert_eq!(ctx.mark_ready().1, [command]);
            assert!(ctx.mark_ready().1.is_empty());
        }
    }

    #[test]
    fn commands_during_startup_share_the_reserved_window_and_keep_order() {
        let mut windows = Windows::new();
        let Some(MenuAction::Create(label)) = route_menu_command(&mut windows, None, "new-file")
        else {
            panic!("expected a new window");
        };
        assert!(route_menu_command(&mut windows, None, "markdown-guide").is_none());
        assert!(route_menu_command(&mut windows, Some(&label), "new-file").is_none());
        assert_eq!(windows.len(), 1);
        let ctx = windows.get_mut(&label).unwrap();
        ctx.pending_paths.push("also.md".into());
        let (paths, commands) = ctx.mark_ready();
        assert_eq!(paths, ["also.md"]);
        assert_eq!(commands, ["new-file", "markdown-guide", "new-file"]);
        assert!(matches!(
            route_menu_command(&mut windows, Some(&label), "new-file"),
            Some(MenuAction::Send(target)) if target == label
        ));
    }

    #[test]
    fn menu_skips_closing_windows_and_does_not_reopen_for_document_commands() {
        let mut windows = Windows::new();
        for command in ["save", "close-tab", "undo", "settings"] {
            assert!(route_menu_command(&mut windows, None, command).is_none());
        }
        assert!(windows.is_empty());
        windows.insert("a".into(), window(None));
        windows.insert("b".into(), window(None));
        assert!(matches!(
            route_menu_command(&mut windows, Some("b"), "open-file"),
            Some(MenuAction::Send(target)) if target == "b"
        ));
        windows.get_mut("b").unwrap().allow_close = true;
        assert!(matches!(
            route_menu_command(&mut windows, Some("b"), "open-file"),
            Some(MenuAction::Send(target)) if target == "a"
        ));
        windows.get_mut("a").unwrap().allow_close = true;
        assert!(matches!(
            route_menu_command(&mut windows, Some("b"), "open-file"),
            Some(MenuAction::Create(_))
        ));
    }
}
