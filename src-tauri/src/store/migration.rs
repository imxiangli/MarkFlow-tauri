use super::*;
use crate::backups::BackupEntry;
use std::path::Path;

pub(super) fn merge_sessions(
    current: Option<SessionState>,
    legacy: Option<SessionState>,
) -> Option<SessionState> {
    let mut current = match current {
        Some(s) => s,
        None => return legacy,
    };
    if let Some(old) = legacy {
        current.root = current.root.or(old.root);
        current.active = current.active.or(old.active);
        for path in old.files {
            if !current.files.contains(&path) {
                current.files.push(path);
            }
        }
    }
    Some(current)
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Legacy {
    settings: Option<Settings>,
    recent: Vec<RecentItem>,
    session: Option<SessionState>,
}

impl Store {
    pub fn import_legacy(&self, source: &Path) -> Result<bool, String> {
        self.import_inner(source).map_err(|e| e.to_string())
    }

    fn import_inner(&self, source: &Path) -> Result<bool, Box<dyn std::error::Error>> {
        let target = self.file.parent().unwrap();
        if source.canonicalize()? == target.canonicalize()? {
            return Err("Select the Electron MarkFlow profile".into());
        }
        if self.data.lock().unwrap().imported {
            return Ok(false);
        }
        let config = source.join("markflow-config.json");
        let old: Legacy = if config.try_exists()? {
            serde_json::from_slice(&fs::read(config)?)?
        } else {
            Legacy::default()
        };
        let mut backups = vec![];
        let dir = source.join("backups");
        if dir.try_exists()? {
            for entry in fs::read_dir(dir)? {
                let entry = entry?;
                if entry.path().extension().is_some_and(|ext| ext == "json")
                    && entry.file_type()?.is_file()
                {
                    let mut item: BackupEntry = serde_json::from_slice(&fs::read(entry.path())?)?;
                    // Never use a foreign filename or overwrite a live backup.
                    item.id = uuid::Uuid::new_v4().to_string();
                    backups.push(item);
                }
            }
        }
        if old.settings.is_none()
            && old.session.is_none()
            && old.recent.is_empty()
            && backups.is_empty()
        {
            return Err("No MarkFlow data found".into());
        }
        let mut data = self.data.lock().unwrap();
        if data.imported {
            return Ok(false);
        }
        let mut next = data.clone();
        if let Some(mut settings) = old.settings {
            settings.update_url = next.settings.update_url.clone();
            next.settings = settings;
        }
        for item in old.recent {
            if next.recent.len() >= MAX_RECENT {
                break;
            }
            if !next.recent.iter().any(|r| r.path == item.path) {
                next.recent.push(item);
            }
        }
        next.imported_session = old.session;
        next.imported = true;
        let dest = target.join("backups");
        fs::create_dir_all(&dest)?;
        // Automatically remove newly created entries if any later write fails.
        let mut staged = vec![];
        for item in backups {
            let mut tmp = tempfile::NamedTempFile::new_in(&dest)?;
            serde_json::to_writer(&mut tmp, &item)?;
            let path = dest.join(format!("{}.json", item.id));
            tmp.persist_noclobber(&path)?;
            staged.push(tempfile::TempPath::try_from_path(path)?);
        }
        self.write(&next)?;
        *data = next;
        for path in staged {
            let _ = path.keep();
        }
        Ok(true)
    }
}

#[test]
fn imports_once_and_preserves_both_profiles_on_failure() {
    let old = tempfile::tempdir().unwrap();
    let new = tempfile::tempdir().unwrap();
    let store = Store::new(new.path().into());
    store.add_recent("current.md", "file");
    let before = fs::read(&store.file).unwrap();
    let path = old.path().join("backups");
    fs::create_dir(&path).unwrap();
    fs::write(old.path().join("markflow-config.json"),r#"{"settings":{"editorFontSize":22},"recent":[{"path":"old.md","kind":"file","time":1}],"session":{"files":["old.md"]}}"#).unwrap();
    let file = path.join("entry.json");
    fs::write(&file, "bad").unwrap();
    assert!(store.import_legacy(old.path()).is_err());
    assert_eq!(before, fs::read(&store.file).unwrap());
    let backup = r#"{"id":"12345678","name":"Draft","kind":"markdown","content":"草稿","savedHash":"","time":1}"#;
    fs::write(&file, backup).unwrap();
    assert!(store.import_legacy(old.path()).unwrap());
    store
        .set_sessions(vec![SessionState {
            root: None,
            active: None,
            files: vec!["current.md".into()],
            ..Default::default()
        }])
        .unwrap();
    let reopened = Store::new(new.path().into());
    assert!(!reopened.import_legacy(old.path()).unwrap());
    assert_eq!(reopened.settings().editor_font_size, 22.);
    assert_eq!(reopened.recent().len(), 2);
    assert_eq!(reopened.sessions()[0].files, ["current.md", "old.md"]);
    assert_eq!(fs::read_to_string(file).unwrap(), backup);
    let restored: Vec<_> = fs::read_dir(new.path().join("backups")).unwrap().collect();
    assert_eq!(restored.len(), 1);
    let entry: BackupEntry =
        serde_json::from_slice(&fs::read(restored[0].as_ref().unwrap().path()).unwrap()).unwrap();
    assert_eq!(entry.content, "草稿");
}
