//! Optimistic concurrency for saves. Watch notifications can arrive after a save.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;
use tempfile::NamedTempFile;

pub const CHANGED: &str = "ECONFLICT";
pub const DELETED: &str = "EDELETED";

// Include file identity so that a rename over the original is visible even if
// the replacement has the same length and modification time.
pub fn stamp(meta: &Metadata) -> String {
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok());
    #[cfg(unix)]
    let identity = {
        use std::os::unix::fs::MetadataExt;
        // Detect chmod even when the filesystem has coarse timestamps.
        (
            meta.dev(),
            meta.ino(),
            meta.ctime(),
            meta.ctime_nsec(),
            meta.mode(),
        )
    };
    #[cfg(not(unix))]
    let identity = meta.created().ok();
    format!("{identity:?}/{modified:?}/{}", meta.len())
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Version {
    pub stamp: String,
    // Streaming documents use metadata only. For regular files also compare
    // the exact bytes, including BOM and line endings, on coarse filesystems.
    pub hash: Option<String>,
}

impl Version {
    pub fn new(meta: &Metadata, bytes: Option<&[u8]>) -> Self {
        Self {
            stamp: stamp(meta),
            hash: bytes.map(|b| format!("{:x}", Sha256::digest(b))),
        }
    }
}

#[derive(Debug)]
pub enum Expected {
    // Exports and new Save As destinations use the system save dialog.
    Any,
    Missing,
    Existing(Version),
}

impl Expected {
    pub fn from_options(options: &Value) -> Result<Self, String> {
        match options.get("expectedVersion") {
            None => Ok(Self::Any),
            Some(Value::Null) => Ok(Self::Missing),
            Some(v) => serde_json::from_value(v.clone())
                .map(Self::Existing)
                .map_err(|e| e.to_string()),
        }
    }

    fn check_stamp(&self, path: &Path) -> Result<(), String> {
        match self {
            Self::Any => Ok(()),
            Self::Missing => match fs::symlink_metadata(path) {
                Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
                Err(e) => Err(e.to_string()),
                Ok(_) => Err(CHANGED.into()),
            },
            Self::Existing(version) => {
                let meta = fs::metadata(path).map_err(open_error)?;
                if stamp(&meta) != version.stamp {
                    return Err(CHANGED.into());
                }
                Ok(())
            }
        }
    }
}

fn open_error(e: io::Error) -> String {
    if e.kind() == ErrorKind::NotFound {
        DELETED.into()
    } else {
        e.to_string()
    }
}

fn verify(file: &mut File, meta: &Metadata, version: &Version) -> Result<(), String> {
    if stamp(meta) != version.stamp {
        return Err(CHANGED.into());
    }
    if let Some(hash) = &version.hash {
        let mut digest = Sha256::new();
        io::copy(file, &mut digest).map_err(|e| e.to_string())?;
        if format!("{:x}", digest.finalize()) != *hash {
            return Err(CHANGED.into());
        }
    }
    Ok(())
}

const TEMP_PREFIX: &str = ".markflow-";
const TEMP_SUFFIX: &str = ".mf-tmp";
const TEMP_ID_LEN: usize = 16;

pub fn is_save_temp(name: &str) -> bool {
    name.strip_prefix(TEMP_PREFIX)
        .and_then(|s| s.strip_suffix(TEMP_SUFFIX))
        .is_some_and(|id| id.len() == TEMP_ID_LEN && id.bytes().all(|b| b.is_ascii_alphanumeric()))
}

// One same-directory file per save. Dropping an uncommitted save (including
// when a window is destroyed) closes and removes only its own temporary file.
pub struct PendingWrite {
    path: PathBuf,
    temp: NamedTempFile,
    expected: Expected,
}

impl PendingWrite {
    pub fn new(path: &Path, expected: Expected) -> Result<Self, String> {
        // Reject stale saves before creating the temporary file or streaming chunks.
        expected.check_stamp(path)?;
        let target = destination(path)?;
        let parent = target.parent().ok_or("Missing parent directory")?;
        if !matches!(expected, Expected::Existing(_)) {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut builder = tempfile::Builder::new();
        builder
            .prefix(TEMP_PREFIX)
            .suffix(TEMP_SUFFIX)
            .rand_bytes(TEMP_ID_LEN);
        #[cfg(unix)]
        if !matches!(expected, Expected::Existing(_)) && !target.exists() {
            // Match File::create for a new document, subject to the user's umask.
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(fs::Permissions::from_mode(0o666));
        }
        let temp = builder.tempfile_in(parent).map_err(open_error)?;
        Ok(Self {
            path: path.to_owned(),
            temp,
            expected,
        })
    }

    pub fn append(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.temp.write_all(bytes).map_err(|e| e.to_string())
    }

    pub fn commit(self) -> Result<Metadata, String> {
        self.temp.as_file().sync_all().map_err(|e| e.to_string())?;
        // Serialize only the version check and replacement across windows.
        // Encoding, chunk writes and syncing never hold this lock.
        static COMMIT: parking_lot::Mutex<()> = parking_lot::Mutex::new(());
        let _guard = COMMIT.lock();
        let file = if matches!(self.expected, Expected::Missing) {
            self.temp
                .persist_noclobber(&self.path)
                .map_err(|e| match e.error.kind() {
                    ErrorKind::AlreadyExists => CHANGED.to_string(),
                    _ => e.error.to_string(),
                })?
        } else {
            let target = destination(&self.path)?;
            self.prepare_replacement(&target)?;
            self.temp.persist(target).map_err(|e| e.error.to_string())?
        };
        // The returned version must describe our commit even if another writer
        // immediately replaces the path.
        file.metadata().map_err(|e| e.to_string())
    }

    fn prepare_replacement(&self, target: &Path) -> Result<(), String> {
        match fs::metadata(target) {
            Ok(meta) if !meta.is_file() => return Err("Not a file".into()),
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::NotFound && matches!(self.expected, Expected::Any) => {
                return Ok(())
            }
            Err(e) => return Err(open_error(e)),
        }
        // A rename needs only directory access. Also check the original file's
        // write access without truncating it, and preserve its permissions.
        let mut original = OpenOptions::new()
            .read(matches!(self.expected, Expected::Existing(_)))
            .write(true)
            .open(target)
            .map_err(open_error)?;
        // Copy permissions from the same open file whose contents we verify.
        let source = original.metadata().map_err(|e| e.to_string())?;
        if let Expected::Existing(version) = &self.expected {
            verify(&mut original, &source, version)?;
            // A hash can take time. Check for a more restrictive mode before
            // making the staged bytes visible to any additional readers.
            self.expected.check_stamp(&self.path)?;
        }
        let temp = self.temp.as_file();
        temp.set_permissions(source.permissions())
            .map_err(|e| e.to_string())?;
        #[cfg(unix)]
        if temp.metadata().map_err(|e| e.to_string())?.permissions() != source.permissions() {
            return Err("Could not preserve file permissions".into());
        }
        // Recheck the path immediately before the atomic replacement.
        self.expected.check_stamp(&self.path)
    }
}

// Write through a symlink instead of replacing the link itself.
fn destination(path: &Path) -> Result<PathBuf, String> {
    if path.is_symlink() {
        fs::canonicalize(path).map_err(open_error)
    } else {
        Ok(path.to_owned())
    }
}

pub fn write(path: &Path, data: &[u8], expected: Expected) -> Result<Metadata, String> {
    let mut pending = PendingWrite::new(path, expected)?;
    pending.append(data)?;
    pending.commit()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::{mf_read_file, mf_write_file};
    use serde_json::json;

    #[test]
    fn incomplete_saves_stay_out_of_the_workspace_tree() {
        use crate::scanner::{scan_folder, ScanOptions};
        let dir = tempfile::tempdir().unwrap();
        let mut pending = PendingWrite::new(&dir.path().join("new.md"), Expected::Missing).unwrap();
        pending.append(b"unfinished").unwrap();
        fs::write(dir.path().join(".notes.mf-tmp"), "user file").unwrap();
        let options = ScanOptions {
            show_hidden_files: true,
            show_all_files: true,
        };
        let tree = scan_folder(dir.path().to_str().unwrap(), &options).unwrap();
        let visible = tree.children.unwrap();
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].name, ".notes.mf-tmp");
        drop(pending);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn simultaneous_commits_can_only_consume_a_version_once() {
        use std::sync::Barrier;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("race.md");
        for existing in [false, true] {
            let [left, right] = if existing {
                fs::write(&path, "original").unwrap();
                let version = Version::new(&fs::metadata(&path).unwrap(), Some(b"original"));
                [
                    Expected::Existing(version.clone()),
                    Expected::Existing(version),
                ]
            } else {
                [Expected::Missing, Expected::Missing]
            };
            let mut first = PendingWrite::new(&path, left).unwrap();
            let mut second = PendingWrite::new(&path, right).unwrap();
            first.append(b"first").unwrap();
            second.append(b"second document").unwrap();
            let ready = Barrier::new(2);
            let (one, two) = std::thread::scope(|s| {
                let handle = s.spawn(|| {
                    ready.wait();
                    first.commit()
                });
                ready.wait();
                let right = second.commit();
                (handle.join().unwrap(), right)
            });
            let (meta, content) = match (one, two) {
                (Ok(meta), Err(e)) if e == CHANGED => (meta, "first"),
                (Err(e), Ok(meta)) if e == CHANGED => (meta, "second document"),
                other => panic!("expected exactly one commit: {other:?}"),
            };
            assert_eq!(fs::read_to_string(&path).unwrap(), content);
            assert_eq!(stamp(&meta), stamp(&fs::metadata(&path).unwrap()));
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        }
    }

    #[cfg(unix)]
    #[test]
    fn replacing_a_document_preserves_the_symlink_to_it() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("real.md");
        let link = dir.path().join("alias.md");
        fs::write(&target, b"before").unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let version = Version::new(&fs::metadata(&link).unwrap(), Some(b"before"));
        write(&link, b"after", Expected::Existing(version)).unwrap();
        assert_eq!(fs::read_link(&link).unwrap(), target);
        assert_eq!(fs::read(&target).unwrap(), b"after");
    }

    #[test]
    fn save_before_watcher_notification_preserves_external_bytes() {
        let path = std::env::temp_dir().join(format!("{}.md", uuid::Uuid::new_v4()));
        let name = path.to_str().unwrap().to_owned();
        fs::write(&path, b"first").unwrap();
        let read = tauri::async_runtime::block_on(mf_read_file(name.clone(), None)).unwrap();
        let options = json!({ "expectedVersion": read["version"] });
        fs::write(&path, b"other").unwrap();
        let save = |opts: Value| mf_write_file(name.clone(), "mine".into(), Some(opts));
        assert_eq!(save(options.clone()), Err(CHANGED.into()));
        assert_eq!(fs::read(&path).unwrap(), b"other");

        // Simulate a coarse filesystem returning identical metadata.
        let mut same_stamp = options.clone();
        same_stamp["expectedVersion"]["stamp"] = json!(stamp(&fs::metadata(&path).unwrap()));
        assert_eq!(save(same_stamp), Err(CHANGED.into()));
        assert_eq!(fs::read(&path).unwrap(), b"other");

        fs::remove_file(&path).unwrap();
        assert_eq!(save(options), Err(DELETED.into()));
        assert!(!path.exists());
        let recreate = json!({ "expectedVersion": null });
        let saved = save(recreate.clone()).unwrap();
        assert_eq!(save(recreate), Err(CHANGED.into()));
        mf_write_file(
            name,
            "ok".into(),
            Some(json!({ "expectedVersion": saved["version"] })),
        )
        .unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"ok");
        fs::remove_file(path).unwrap();
    }
}

#[cfg(all(test, unix))]
mod permission_tests {
    use super::*;
    use crate::commands::mf_write_file;
    use crate::largefile::Sessions;
    use crate::textfile::{LineEnding, TextEncoding};
    use serde_json::json;
    use std::os::unix::fs::PermissionsExt;

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o7777
    }

    #[test]
    fn regular_and_streamed_saves_keep_the_original_mode() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("doc.md");
        let name = path.to_str().unwrap();
        let sessions = Sessions::default();
        for bits in [0o600, 0o640, 0o751, 0o755] {
            fs::write(&path, "before").unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(bits)).unwrap();
            let version = Version::new(&fs::metadata(&path).unwrap(), Some(b"before"));
            let saved = mf_write_file(
                name.into(),
                "regular".into(),
                Some(json!({ "expectedVersion": version })),
            )
            .unwrap();
            assert_eq!(fs::read(&path).unwrap(), b"regular");
            assert_eq!(mode(&path), bits);

            let id = sessions
                .begin_write(
                    name,
                    TextEncoding::Utf8,
                    LineEnding::Lf,
                    Expected::from_options(&json!({ "expectedVersion": saved["version"] }))
                        .unwrap(),
                )
                .unwrap();
            sessions.write_chunk(&id, "first").unwrap();
            let temp = fs::read_dir(dir.path())
                .unwrap()
                .flatten()
                .find(|entry| is_save_temp(&entry.file_name().to_string_lossy()))
                .unwrap();
            assert_eq!(mode(&temp.path()) & 0o077, 0);
            sessions.write_chunk(&id, " second").unwrap();
            sessions.end_write(&id).unwrap();
            assert_eq!(fs::read(&path).unwrap(), b"first second");
            assert_eq!(mode(&path), bits);
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        }
    }

    #[test]
    fn permission_change_during_a_save_preserves_the_original() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("script.sh");
        fs::write(&path, "before").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        let version = Version::new(&fs::metadata(&path).unwrap(), None);
        let mut pending = PendingWrite::new(&path, Expected::Existing(version)).unwrap();
        pending.append(b"after").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(pending.commit().unwrap_err(), CHANGED);
        assert_eq!(mode(&path), 0o600);
        assert_eq!(fs::read(&path).unwrap(), b"before");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_writable_directory_does_not_bypass_read_only_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("readonly.md");
        fs::write(&path, "before").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o444)).unwrap();
        // A privileged test runner may have write access despite the mode.
        if OpenOptions::new().write(true).open(&path).is_ok() {
            return;
        }
        let version = Version::new(&fs::metadata(&path).unwrap(), Some(b"before"));
        for expected in [Expected::Existing(version), Expected::Any] {
            assert!(write(&path, b"after", expected).is_err());
            assert_eq!(mode(&path), 0o444);
            assert_eq!(fs::read(&path).unwrap(), b"before");
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        }
    }

    #[test]
    fn save_as_uses_destination_permissions_at_commit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("destination.md");
        fs::write(&path, "before").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        let mut pending = PendingWrite::new(&path, Expected::Any).unwrap();
        pending.append(b"after").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o750)).unwrap();
        pending.commit().unwrap();
        assert_eq!(mode(&path), 0o750);
        assert_eq!(fs::read(&path).unwrap(), b"after");
    }
}
