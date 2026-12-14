use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupEntry {
    pub id: String,
    pub path: Option<String>,
    pub name: String,
    pub kind: String,
    pub language: Option<String>,
    pub content: String,
    pub encoding: Option<String>,
    pub eol: Option<String>,
    pub saved_hash: String,
    pub time: f64,
}

// Startup leftovers and stashes from closed windows are each claimed once.
static PENDING: Mutex<Vec<BackupEntry>> = Mutex::new(Vec::new());

pub fn load_startup_backups(dir: &PathBuf) {
    let mut found = Vec::new();
    let entries = fs::read_dir(dir).ok();
    if let Some(entries) = entries {
        for ent in entries.flatten() {
            let name = ent.file_name().to_string_lossy().to_string();
            let file = ent.path();
            if name.ends_with(".tmp") {
                let _ = fs::remove_file(file);
                continue;
            }
            if !name.ends_with(".json") {
                continue;
            }
            if let Ok(raw) = fs::read_to_string(&file) {
                if let Ok(v) = serde_json::from_str::<BackupEntry>(&raw) {
                    if v.id.len() >= 8 {
                        found.push(v);
                    }
                }
            }
        }
    }
    found.sort_by(|a, b| {
        a.time
            .partial_cmp(&b.time)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    *PENDING.lock().unwrap() = found;
}

pub fn claim_backups(reserved: &std::collections::HashSet<&str>) -> Vec<BackupEntry> {
    let mut pending = PENDING.lock().unwrap();
    let (keep, claimed) = pending
        .drain(..)
        .partition(|b| reserved.contains(b.id.as_str()));
    *pending = keep;
    claimed
}

pub fn backups_dir(app_data: &PathBuf) -> PathBuf {
    app_data.join("backups")
}

pub fn write_backup(dir: &PathBuf, entry: Value) -> Result<(), String> {
    let entry: BackupEntry = serde_json::from_value(entry).map_err(|e| e.to_string())?;
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let file = dir.join(format!("{}.json", entry.id));
    let tmp = dir.join(format!("{}.json.tmp", entry.id));
    fs::write(&tmp, serde_json::to_string(&entry).unwrap()).map_err(|e| e.to_string())?;
    fs::rename(tmp, file).map_err(|e| e.to_string())
}

pub fn delete_backups(dir: &PathBuf, ids: Vec<String>) -> Result<(), String> {
    for id in ids {
        let file = dir.join(format!("{}.json", id));
        let _ = fs::remove_file(file);
    }
    Ok(())
}

pub fn stash_backups(dir: &PathBuf, ids: Vec<String>) -> Result<(), String> {
    // Do not hand a partial set to another window if the caller has to retry.
    let mut entries = Vec::new();
    for id in ids {
        let raw = fs::read(dir.join(format!("{}.json", id))).map_err(|e| e.to_string())?;
        let entry: BackupEntry = serde_json::from_slice(&raw).map_err(|e| e.to_string())?;
        if entry.id != id {
            return Err("Backup ID mismatch".into());
        }
        entries.push(entry);
    }
    let mut pending = PENDING.lock().unwrap();
    for entry in entries {
        if !pending.iter().any(|e| e.id == entry.id) {
            pending.push(entry);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn claim_backups() -> Vec<BackupEntry> {
        super::claim_backups(&Default::default())
    }

    #[test]
    fn stash_is_claimed_once_by_the_next_window_and_survives_restart() {
        let id = uuid::Uuid::new_v4().to_string();
        let dir = std::env::temp_dir().join(&id);
        load_startup_backups(&dir);
        assert!(claim_backups().is_empty());
        write_backup(
            &dir,
            json!({
                "id": id, "path": null, "name": "未命名.md", "kind": "markdown",
                "content": "last edit", "savedHash": "", "time": 123
            }),
        )
        .unwrap();
        assert!(stash_backups(&dir, vec![id.clone(), "missing".into()]).is_err());
        assert!(claim_backups().is_empty());
        stash_backups(&dir, vec![id.clone(), id.clone()]).unwrap();
        assert!(super::claim_backups(&[id.as_str()].into()).is_empty());
        let restored = claim_backups();
        assert_eq!(restored.len(), 1);
        assert_eq!(restored[0].content, "last edit");
        assert!(claim_backups().is_empty());
        load_startup_backups(&dir);
        assert_eq!(claim_backups()[0].id, id);
        delete_backups(&dir, vec![id]).unwrap();
        load_startup_backups(&dir);
        assert!(claim_backups().is_empty());
        fs::remove_dir(dir).unwrap();
    }
}
