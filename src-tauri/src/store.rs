use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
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
            show_all_files: false,
            show_hidden_files: false,
            open_parent_folder: false,
            restore_session: true,
            image_folder: "assets".into(),
            enable_plantuml: false,
            plantuml_server: "https://www.plantuml.com/plantuml".into(),
            sidebar_width: 260.0,
            split_ratio: 0.5,
            auto_check_updates: true,
            auto_download_updates: true,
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

#[derive(Clone, Serialize, Deserialize)]
pub struct SessionState {
    pub root: Option<String>,
    pub files: Vec<String>,
    pub active: Option<String>,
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
    settings: Settings,
    recent: Vec<RecentItem>,
    session: Option<SessionState>,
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
            settings: Settings::default(),
            recent: vec![],
            session: None,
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
        let session = v.get("session").and_then(|s| serde_json::from_value(s.clone()).ok());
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
        StoreData {
            settings,
            recent,
            session,
            window_state,
        }
    }

    pub fn flush(&self) {
        let data = self.data.lock().unwrap();
        let tmp = self.file.with_extension("json.tmp");
        if let Ok(body) = serde_json::to_string_pretty(&*data) {
            if fs::write(&tmp, body).is_ok() {
                let _ = fs::rename(&tmp, &self.file);
            }
        }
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
        self.schedule_save();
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
        self.schedule_save();
        out
    }

    pub fn clear_recent(&self) -> Vec<RecentItem> {
        let mut data = self.data.lock().unwrap();
        data.recent.clear();
        drop(data);
        self.schedule_save();
        vec![]
    }

    pub fn session(&self) -> Option<SessionState> {
        self.data.lock().unwrap().session.clone()
    }

    pub fn set_session(&self, session: SessionState) {
        self.data.lock().unwrap().session = Some(session);
        self.schedule_save();
    }

    pub fn window_state(&self) -> WindowState {
        self.data.lock().unwrap().window_state.clone()
    }

    pub fn set_window_state(&self, ws: WindowState) {
        self.data.lock().unwrap().window_state = ws;
        self.schedule_save();
    }

    fn schedule_save(&self) {
        let file = self.file.clone();
        let data = self.data.lock().unwrap();
        let snapshot = serde_json::to_value(&*data).ok();
        drop(data);
        if let Some(snapshot) = snapshot {
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(300));
                let tmp = file.with_extension("json.tmp");
                if fs::write(&tmp, serde_json::to_string_pretty(&snapshot).unwrap_or_default()).is_ok() {
                    let _ = fs::rename(&tmp, &file);
                }
            });
        }
    }
}