//! Finder can send Opened before Tauri calls setup. Keep these paths with the
//! command-line arguments so they suppress session restore and use one router.
use crate::{app_state::SharedState, windows};
use parking_lot::Mutex;
use std::path::Path;
use tauri::{AppHandle, Manager, Url};

pub fn file_path(url: Url) -> Option<String> {
    if url.scheme() != "file" {
        return None;
    }
    url.to_file_path().ok()?.into_os_string().into_string().ok()
}

pub fn paths_from_args(argv: impl IntoIterator<Item = String>, cwd: &Path) -> Vec<String> {
    argv.into_iter()
        .skip(1)
        .filter(|p| !p.is_empty() && !p.starts_with('-'))
        .filter_map(|p| {
            if p.contains("://") {
                file_path(Url::parse(&p).ok()?)
            } else {
                Some(cwd.join(p).to_string_lossy().into_owned())
            }
        })
        // The OS may append options with separate values (e.g. "-... YES").
        // Only paths that the file router can open should suppress restore.
        .filter(|p| std::fs::metadata(p).is_ok_and(|m| m.is_file() || m.is_dir()))
        .collect()
}

pub struct LaunchPaths(Mutex<Option<Vec<String>>>);

impl LaunchPaths {
    pub fn new() -> Self {
        Self(Mutex::new(Some(Vec::new())))
    }

    // Take the queue once. Later requests go directly to the running app.
    pub fn take(&self) -> Vec<String> {
        self.0.lock().take().unwrap_or_default()
    }

    fn enqueue_or_forward(&self, paths: Vec<String>) -> Option<Vec<String>> {
        if let Some(queued) = self.0.lock().as_mut() {
            queued.extend(paths);
            None
        } else {
            Some(paths)
        }
    }
}

pub fn open(app: &AppHandle, paths: Vec<String>) {
    if paths.is_empty() {
        return;
    }
    let Some(paths) = app.state::<LaunchPaths>().enqueue_or_forward(paths) else {
        return;
    };
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<SharedState>();
        if let Err(err) = windows::open_paths(&app, &state, paths, None) {
            eprintln!("Failed to open documents: {err}");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn early_open_events_are_consumed_once_and_later_events_are_forwarded() {
        let pending = LaunchPaths::new();
        assert_eq!(pending.enqueue_or_forward(vec!["a.md".into()]), None);
        assert_eq!(
            pending.enqueue_or_forward(vec!["b.md".into(), "c.md".into()]),
            None
        );
        assert_eq!(pending.take(), ["a.md", "b.md", "c.md"]);
        assert_eq!(
            pending.enqueue_or_forward(vec!["d.md".into()]),
            Some(vec!["d.md".into()])
        );
        assert!(pending.take().is_empty());
    }

    #[test]
    fn local_file_urls_decode_special_characters_exactly_once() {
        let path = std::env::temp_dir().join("文件夹/文档 #1+50%2F.md");
        let url = Url::from_file_path(&path).unwrap();
        assert_eq!(file_path(url).as_deref(), path.to_str());
        assert_eq!(
            file_path(Url::parse("https://example.org/a.md").unwrap()),
            None
        );
        #[cfg(unix)]
        assert_eq!(file_path(Url::parse("file://remote/a.md").unwrap()), None);
    }

    #[test]
    fn launch_arguments_resolve_relative_paths_and_skip_options_and_web_urls() {
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path();
        let file = cwd.join("空 格.md");
        std::fs::create_dir(cwd.join("subdir")).unwrap();
        std::fs::write(&file, "notes").unwrap();
        let args = [
            "MarkFlow".into(),
            "-psn_0_123".into(),
            "-NSDocumentRevisionsDebugMode".into(),
            "YES".into(),
            "subdir".into(),
            Url::from_file_path(&file).unwrap().to_string(),
            "https://example.org/file.md".into(),
        ];
        assert_eq!(
            paths_from_args(args, cwd),
            [cwd.join("subdir").to_string_lossy(), file.to_string_lossy()]
        );
    }
}
