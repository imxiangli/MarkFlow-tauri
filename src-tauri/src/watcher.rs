use notify::{Config, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Duration;

#[derive(Clone, Debug)]
pub struct TreeChange {
    pub path: String,
    pub exists: bool,
    pub is_dir: bool,
}

pub struct TreeWatcher {
    _watcher: Option<RecommendedWatcher>,
}

pub fn watch_tree<F, R>(root: &str, ignore_name: F, on_change: R, on_rescan: impl Fn() + Send + Sync + 'static) -> TreeWatcher
where
    F: Fn(&str) -> bool + Send + Sync + 'static,
    R: Fn(TreeChange) + Send + Sync + 'static,
{
    let root_path = PathBuf::from(root);
    let (tx, rx): (Sender<Result<notify::Event, notify::Error>>, Receiver<_>) = channel();
    let mut watcher = match RecommendedWatcher::new(
        move |res| {
            let _ = tx.send(res);
        },
        Config::default(),
    ) {
        Ok(watcher) => watcher,
        Err(err) => {
            eprintln!("workspace watcher: {err}");
            return TreeWatcher { _watcher: None };
        }
    };
    if let Err(err) = watcher.watch(&root_path, RecursiveMode::Recursive) {
        eprintln!("workspace watch {root}: {err}");
        return TreeWatcher { _watcher: None };
    }

    let delay = Duration::from_millis(120);
    std::thread::spawn(move || {
        // One thread debounces every path. A thread per event deadlocks the UI when a build
        // writes thousands of files (for example `target/` during `cargo watch`).
        let mut due: HashMap<PathBuf, std::time::Instant> = HashMap::new();
        loop {
            let wait = due.values().map(|t| t.saturating_duration_since(std::time::Instant::now())).min();
            let incoming = match wait {
                Some(d) if d.is_zero() => None,
                Some(d) => match rx.recv_timeout(d) {
                    Ok(msg) => Some(msg),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => None,
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                },
                None => match rx.recv() {
                    Ok(msg) => Some(msg),
                    Err(_) => break,
                },
            };
            if let Some(msg) = incoming {
                let Ok(event) = msg else { continue };
                match event.kind {
                    EventKind::Any | EventKind::Other => {
                        // A bare event is an overflow rescan. Events that only touch ignored
                        // directories (target/, node_modules/) must not rebuild the whole tree.
                        let relevant = event.paths.is_empty()
                            || event.paths.iter().any(|path| path_visible(path, &root_path, &ignore_name));
                        if relevant {
                            on_rescan();
                        }
                        continue;
                    }
                    _ => {}
                }
                let ready_at = std::time::Instant::now() + delay;
                for path in event.paths {
                    if path_visible(&path, &root_path, &ignore_name) {
                        due.insert(path, ready_at);
                    }
                }
            }
            let now = std::time::Instant::now();
            let ready: Vec<PathBuf> = due.iter().filter(|(_, at)| **at <= now).map(|(p, _)| p.clone()).collect();
            for path in ready {
                due.remove(&path);
                let (exists, is_dir) = match std::fs::metadata(&path) {
                    Ok(m) => (true, m.is_dir()),
                    Err(_) => (false, false),
                };
                on_change(TreeChange {
                    path: path.to_string_lossy().to_string(),
                    exists,
                    is_dir,
                });
            }
        }
    });

    TreeWatcher { _watcher: Some(watcher) }
}

fn path_visible(path: &Path, root: &Path, ignore_name: &impl Fn(&str) -> bool) -> bool {
    path.strip_prefix(root)
        .ok()
        .and_then(|rel| rel.to_str())
        .map(|rel| {
            rel.split(|c| c == '/' || c == '\\')
                .filter(|s| !s.is_empty())
                .all(|seg| !ignore_name(seg))
        })
        .unwrap_or(true)
}

pub fn watch_files(paths: Vec<String>, on_change: impl Fn(String, bool) + Send + 'static) -> RecommendedWatcher {
    let (tx, rx) = channel();
    let mut watcher = RecommendedWatcher::new(
        move |res| {
            let _ = tx.send(res);
        },
        Config::default(),
    )
    .expect("extra watcher");
    for p in &paths {
        let _ = watcher.watch(Path::new(p), RecursiveMode::NonRecursive);
    }
    std::thread::spawn(move || {
        while let Ok(Ok(event)) = rx.recv() {
            for path in event.paths {
                let exists = std::fs::metadata(&path).is_ok();
                on_change(path.to_string_lossy().to_string(), exists);
            }
        }
    });
    watcher
}