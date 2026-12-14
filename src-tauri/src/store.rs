use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

#[derive(Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub language: String,
    pub theme: String,
    pub view_mode: String,
    pub editor_font_size: f64,
    pub editor_font_family: String,
    pub preview_font_size: f64,
    pub preview_font_family: String,
    pub preview_width: String,
    pub line_numbers: bool,
    pub line_wrapping: bool,
    pub minimap: bool,
    pub auto_save: bool,
    pub sync_scroll: bool,
    pub show_all_files: bool,
    pub show_hidden_files: bool,
    pub open_parent_folder: bool,
    pub restore_session: bool,
    pub image_folder: String,
    #[serde(rename = "enablePlantUML", alias = "enablePlantuml")]
    pub enable_plantuml: bool,
    pub plantuml_server: String,
    pub sidebar_width: f64,
    pub split_ratio: f64,
    pub auto_check_updates: bool,
    pub auto_download_updates: bool,
    pub update_url: String,
    pub dblclick_to_edit: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            language: "auto".into(),
            theme: "system".into(),
            view_mode: "preview".into(),
            editor_font_size: 14.0,
            editor_font_family: String::new(),
            preview_font_size: 16.0,
            preview_font_family: String::new(),
            preview_width: "medium".into(),
            line_numbers: true,
            line_wrapping: true,
            minimap: true,
            auto_save: false,
            sync_scroll: true,
            show_all_files: true,
            show_hidden_files: false,
            open_parent_folder: false,
            restore_session: true,
            image_folder: "assets".into(),
            enable_plantuml: false,
            plantuml_server: "https://www.plantuml.com/plantuml".into(),
            sidebar_width: 260.0,
            split_ratio: 0.5,
            auto_check_updates: true,
            auto_download_updates: false,
            update_url: String::new(),
            dblclick_to_edit: true,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct RecentItem {
    pub path: String,
    pub kind: String,
    pub time: f64,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SessionState {
    pub root: Option<String>,
    pub files: Vec<String>,
    pub active: Option<String>,
    pub tabs: Vec<SessionTab>,
    pub active_tab: Option<usize>,
    pub sidebar_visible: Option<bool>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionTab {
    pub backup_id: Option<String>,
    // The renderer owns tab metadata (path, view, selection and scroll offsets).
    #[serde(flatten)]
    pub details: serde_json::Map<String, Value>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct WindowState {
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub width: f64,
    pub height: f64,
    pub maximized: bool,
}

#[derive(Clone, Serialize, Deserialize)]
struct StoreData {
    #[serde(default)]
    imported: bool,
    #[serde(default)]
    imported_session: Option<SessionState>,
    settings: Settings,
    recent: Vec<RecentItem>,
    session: Option<SessionState>,
    #[serde(default, rename = "otherSessions")]
    other_sessions: Vec<SessionState>,
    #[serde(rename = "windowState")]
    window_state: WindowState,
}

pub struct Store {
    file: PathBuf,
    data: Mutex<StoreData>,
}

const MAX_RECENT: usize = 20;

impl Store {
    pub fn new(dir: PathBuf) -> Self {
        fs::create_dir_all(&dir).ok();
        let file = dir.join("markflow-config.json");
        let data = Mutex::new(Self::load(&file));
        Self { file, data }
    }

    fn load(file: &PathBuf) -> StoreData {
        let fallback = StoreData {
            imported: false,
            imported_session: None,
            settings: Settings::default(),
            recent: vec![],
            session: None,
            other_sessions: vec![],
            window_state: WindowState {
                x: None,
                y: None,
                width: 1280.0,
                height: 820.0,
                maximized: false,
            },
        };
        let Ok(raw) = fs::read_to_string(file) else {
            return fallback;
        };
        let Ok(v) = serde_json::from_str::<Value>(&raw) else {
            return fallback;
        };
        let settings = v
            .get("settings")
            .and_then(|s| serde_json::from_value(s.clone()).ok())
            .unwrap_or_default();
        let recent = v
            .get("recent")
            .and_then(|r| serde_json::from_value(r.clone()).ok())
            .unwrap_or_default();
        let session = v
            .get("session")
            .and_then(|s| serde_json::from_value(s.clone()).ok());
        let window_state = v
            .get("windowState")
            .and_then(|w| serde_json::from_value(w.clone()).ok())
            .unwrap_or(WindowState {
                x: None,
                y: None,
                width: 1280.0,
                height: 820.0,
                maximized: false,
            });
        // Keep the imported session separate until restart so closing the
        // settings window cannot overwrite it with the current tab list.
        let imported: Option<SessionState> = v
            .get("imported_session")
            .and_then(|s| serde_json::from_value(s.clone()).ok());
        let session = merge_sessions(session, imported);
        StoreData {
            imported: v["imported"].as_bool().unwrap_or(false),
            imported_session: None,
            settings,
            recent,
            session,
            other_sessions: v["otherSessions"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|s| serde_json::from_value(s.clone()).ok())
                .collect(),
            window_state,
        }
    }

    // Serialize the current state and replace the file under one lock. An old
    // background snapshot must never overwrite a later change during exit.
    pub fn flush(&self) -> std::io::Result<()> {
        let data = self.data.lock().unwrap();
        self.write(&data)
    }

    fn write(&self, data: &StoreData) -> std::io::Result<()> {
        let mut tmp = tempfile::NamedTempFile::new_in(self.file.parent().unwrap())?;
        serde_json::to_writer_pretty(&mut tmp, data)?;
        tmp.persist(&self.file)?;
        Ok(())
    }

    pub fn settings(&self) -> Settings {
        self.data.lock().unwrap().settings.clone()
    }

    pub fn set_settings(&self, partial: Value) -> Settings {
        let mut data = self.data.lock().unwrap();
        let mut current = serde_json::to_value(&data.settings).unwrap();
        if let Some(obj) = partial.as_object() {
            if let Some(cur) = current.as_object_mut() {
                for (k, v) in obj {
                    cur.insert(k.clone(), v.clone());
                }
            }
        }
        data.settings = serde_json::from_value(current).unwrap_or_default();
        let next = data.settings.clone();
        drop(data);
        self.save();
        next
    }

    pub fn recent(&self) -> Vec<RecentItem> {
        self.data.lock().unwrap().recent.clone()
    }

    pub fn add_recent(&self, path: &str, kind: &str) -> Vec<RecentItem> {
        let mut data = self.data.lock().unwrap();
        data.recent.retain(|r| r.path != path);
        data.recent.insert(
            0,
            RecentItem {
                path: path.to_string(),
                kind: kind.to_string(),
                time: chrono::Utc::now().timestamp_millis() as f64,
            },
        );
        data.recent.truncate(MAX_RECENT);
        let out = data.recent.clone();
        drop(data);
        self.save();
        out
    }

    pub fn clear_recent(&self) -> Vec<RecentItem> {
        let mut data = self.data.lock().unwrap();
        data.recent.clear();
        drop(data);
        self.save();
        vec![]
    }

    pub fn sessions(&self) -> Vec<SessionState> {
        let data = self.data.lock().unwrap();
        data.session
            .iter()
            .chain(&data.other_sessions)
            .cloned()
            .collect()
    }

    pub fn set_sessions(&self, sessions: Vec<SessionState>) -> std::io::Result<()> {
        let mut data = self.data.lock().unwrap();
        let mut sessions = sessions.into_iter();
        data.session = sessions.next();
        data.other_sessions = sessions.collect();
        self.write(&data)
    }

    pub fn window_state(&self) -> WindowState {
        self.data.lock().unwrap().window_state.clone()
    }

    pub fn set_window_state(&self, ws: WindowState) {
        self.data.lock().unwrap().window_state = ws;
        self.save();
    }

    fn save(&self) {
        if let Err(e) = self.flush() {
            eprintln!("Cannot persist preferences: {e}");
        }
    }
}

#[test]
fn file_tree_shows_all_files_by_default_and_respects_opt_out() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path().into());
    assert!(store.settings().show_all_files);
    assert!(!store.settings().show_hidden_files);
    store.set_settings(serde_json::json!({ "showAllFiles": false }));
    assert!(!Store::new(dir.path().into()).settings().show_all_files);
}

#[test]
fn immediate_restart_keeps_latest_changes() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path().into());
    store.set_settings(serde_json::json!({"editorFontSize":22}));
    store.add_recent("a.md", "file");
    store
        .set_sessions(vec![SessionState {
            root: None,
            files: vec!["a.md".into()],
            active: Some("a.md".into()),
            ..Default::default()
        }])
        .unwrap();
    let reopened = Store::new(dir.path().into());
    assert_eq!(reopened.settings().editor_font_size, 22.);
    assert_eq!(reopened.recent()[0].path, "a.md");
    assert_eq!(reopened.sessions()[0].active.as_deref(), Some("a.md"));
}

mod migration;
use migration::merge_sessions;
