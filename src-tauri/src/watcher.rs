use crate::scanner::{is_ignored_name, ScanOptions};
use notify::{Config, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use parking_lot::RwLock;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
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

pub fn watch_tree(
    root: &str,
    options: Arc<RwLock<ScanOptions>>,
    on_change: impl Fn(TreeChange) + Send + 'static,
    on_rescan: impl Fn() + Send + 'static,
) -> TreeWatcher {
    let root_path = PathBuf::from(root);
    // FSEvents reports canonical paths, e.g. /private/var for a /var workspace.
    #[cfg(target_os = "macos")]
    let root_path = root_path.canonicalize().unwrap_or(root_path);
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
        // Use the current filter without restarting the recursive OS watch.
        let visible = |path: &Path| path_visible(path, &root_path, &options.read());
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
                        let relevant = event.paths.is_empty() || event.paths.iter().any(|path| visible(path));
                        if relevant {
                            on_rescan();
                        }
                        continue;
                    }
                    _ => {}
                }
                let ready_at = std::time::Instant::now() + delay;
                for path in event.paths {
                    if visible(&path) {
                        due.insert(path, ready_at);
                    }
                }
            }
            let now = std::time::Instant::now();
            let ready: Vec<PathBuf> = due.iter().filter(|(_, at)| **at <= now).map(|(p, _)| p.clone()).collect();
            for path in ready {
                due.remove(&path);
                if !visible(&path) {
                    continue;
                }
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

fn path_visible(path: &Path, root: &Path, options: &ScanOptions) -> bool {
    path.strip_prefix(root)
        .ok()
        .and_then(|rel| rel.to_str())
        .map(|rel| {
            rel.split(|c| c == '/' || c == '\\')
                .filter(|s| !s.is_empty())
                .all(|seg| !is_ignored_name(seg, options))
        })
        .unwrap_or(true)
}

// Watch the parents of open documents independently of the filtered workspace
// tree. Watching a file itself loses the subscription on delete or atomic rename.
#[derive(serde::Deserialize)]
pub struct WatchedFile {
    pub path: String,
    pub stamp: Option<String>,
}

enum FileEvent {
    Paths(Vec<WatchedFile>),
    Check,
    Stop,
}

pub struct FileWatcher(Sender<FileEvent>);

impl FileWatcher {
    pub fn new(on_change: impl Fn(&str, bool) + Send + 'static) -> Self {
        let (tx, rx) = channel();
        let wake = tx.clone();
        std::thread::spawn(move || {
            let pending = Arc::new(AtomicBool::new(false));
            let queued = pending.clone();
            let mut watcher =
                notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                    if !matches!(event, Ok(e) if matches!(e.kind, EventKind::Access(_)))
                        && !queued.swap(true, Ordering::Relaxed)
                    {
                        let _ = wake.send(FileEvent::Check);
                    }
                })
                .ok();
            let mut parents = HashSet::<PathBuf>::new();
            let mut files = Vec::<WatchedFile>::new();
            loop {
                // Reconcile occasionally even if a directory disappeared, a
                // network volume dropped events or a native watch failed.
                match rx.recv_timeout(Duration::from_secs(5)) {
                    Ok(FileEvent::Stop) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                        break
                    }
                    Ok(FileEvent::Paths(next)) => {
                        files = next;
                        let dirs: HashSet<_> = files
                            .iter()
                            .filter_map(|f| Path::new(&f.path).parent().map(Path::to_owned))
                            .collect();
                        if let Some(w) = watcher.as_mut() {
                            for dir in parents.difference(&dirs) {
                                let _ = w.unwatch(dir);
                            }
                            for dir in dirs.difference(&parents) {
                                let _ = w.watch(dir, RecursiveMode::NonRecursive);
                            }
                        }
                        parents = dirs;
                    }
                    Ok(FileEvent::Check) => {
                        // Coalesce bursts without delaying indefinitely on a busy directory.
                        std::thread::sleep(Duration::from_millis(120));
                        pending.store(false, Ordering::Relaxed);
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                }
                for file in &mut files {
                    let stamp = match std::fs::metadata(&file.path) {
                        Ok(meta) => Some(crate::disk::stamp(&meta)),
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                        Err(_) => continue,
                    };
                    if stamp != file.stamp {
                        file.stamp = stamp;
                        on_change(&file.path, file.stamp.is_some());
                    }
                }
            }
        });
        Self(tx)
    }

    pub fn set_files(&self, files: Vec<WatchedFile>) {
        let _ = self.0.send(FileEvent::Paths(files));
    }
}

impl Drop for FileWatcher {
    fn drop(&mut self) {
        let _ = self.0.send(FileEvent::Stop);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn open_documents_survive_replace_delete_and_recreate() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let ignored = dir.join("node_modules");
        fs::create_dir_all(&ignored).unwrap();
        let path = ignored.join(".notes.md");
        let name = path.to_str().unwrap().to_owned();
        fs::write(&path, "first").unwrap();
        let stamp = crate::disk::stamp(&fs::metadata(&path).unwrap());
        let (tx, rx) = channel();
        let watcher = FileWatcher::new(move |p, exists| {
            let _ = tx.send((p.to_owned(), exists));
        });
        let next = || rx.recv_timeout(Duration::from_secs(7)).unwrap();

        // The file can change between reading it and registering the watch.
        fs::write(&path, "before registration").unwrap();
        watcher.set_files(vec![WatchedFile {
            path: name.clone(),
            stamp: Some(stamp),
        }]);
        assert_eq!(next(), (name.clone(), true));
        let temp = ignored.join("other.md");
        fs::write(&temp, "replacement").unwrap();
        fs::rename(&temp, &path).unwrap();
        assert_eq!(next(), (name.clone(), true));
        fs::remove_file(&path).unwrap();
        assert_eq!(next(), (name.clone(), false));
        fs::write(&path, "recreated").unwrap();
        assert_eq!(next(), (name, true));
        drop(watcher);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn workspace_filter_changes_without_reopening_the_folder() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir_all(dir.join(".notes")).unwrap();
        let options = Arc::new(RwLock::new(ScanOptions::default()));
        let (tx, rx) = channel();
        let watcher = watch_tree(
            dir.to_str().unwrap(),
            options.clone(),
            move |change| {
                let _ = tx.send(change);
            },
            || {},
        );
        let wait_for = |name: &str, exists: bool| {
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            loop {
                let timeout = deadline.saturating_duration_since(std::time::Instant::now());
                let change = rx.recv_timeout(timeout).expect("missing workspace event");
                let path = Path::new(&change.path);
                assert!(!path.ends_with(".filtered.md"));
                if path.ends_with(name) && change.exists == exists {
                    break;
                }
            }
        };

        options.write().show_hidden_files = true;
        let original = dir.join(".created.md");
        let renamed = dir.join(".notes/renamed.md");
        fs::write(&original, "first").unwrap();
        wait_for(".created.md", true);
        fs::rename(original, &renamed).unwrap();
        wait_for(".notes/renamed.md", true);
        fs::remove_file(renamed).unwrap();
        wait_for(".notes/renamed.md", false);

        // A visible file serves as a positive control while hidden files are off.
        options.write().show_hidden_files = false;
        fs::write(dir.join(".filtered.md"), "hidden").unwrap();
        fs::write(dir.join("visible.md"), "visible").unwrap();
        wait_for("visible.md", true);
        options.write().show_hidden_files = true;
        fs::write(dir.join(".again.md"), "after toggling").unwrap();
        wait_for(".again.md", true);
        drop(watcher);
        fs::remove_dir_all(dir).unwrap();
    }
}
