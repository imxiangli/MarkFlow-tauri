use serde_json::{json, Value};
use std::sync::Mutex;
use tauri::AppHandle;
use tauri_plugin_updater::UpdaterExt;

fn state_lock() -> &'static Mutex<Value> {
    static STATE: std::sync::OnceLock<Mutex<Value>> = std::sync::OnceLock::new();
    STATE.get_or_init(|| {
        Mutex::new(json!({
          "status": "disabled",
          "currentVersion": env!("CARGO_PKG_VERSION"),
          "baseVersion": env!("CARGO_PKG_VERSION"),
          "hot": false,
          "disabledReason": "dev"
        }))
    })
}

pub fn get_state() -> Value {
    state_lock().lock().unwrap().clone()
}

fn set_state(patch: Value) {
    let mut cur = state_lock().lock().unwrap();
    if let (Some(obj), Some(patch_obj)) = (cur.as_object_mut(), patch.as_object()) {
        for (k, v) in patch_obj {
            obj.insert(k.clone(), v.clone());
        }
    }
}

pub async fn check(app: &AppHandle) -> Result<Value, String> {
    if cfg!(debug_assertions) {
        set_state(json!({ "status": "disabled", "disabledReason": "dev" }));
        return Ok(get_state());
    }
    set_state(json!({ "status": "checking" }));
    let updater = app.updater().map_err(|e| e.to_string())?;
    match updater.check().await {
        Ok(Some(update)) => {
            set_state(json!({
              "status": "available",
              "latestVersion": update.version,
              "notes": update.body,
            }));
        }
        Ok(None) => set_state(json!({ "status": "up-to-date" })),
        Err(e) => set_state(json!({ "status": "error", "error": e.to_string() })),
    }
    Ok(get_state())
}

pub async fn download(app: &AppHandle) -> Result<Value, String> {
    let updater = app.updater().map_err(|e| e.to_string())?;
  set_state(json!({ "status": "downloading" }));
    if let Ok(Some(update)) = updater.check().await {
        let _ = update.download_and_install(|_, _| {}, || {}).await;
        set_state(json!({ "status": "ready" }));
    }
    Ok(get_state())
}

pub async fn install(app: &AppHandle) -> Result<(), String> {
    let updater = app.updater().map_err(|e| e.to_string())?;
    if let Ok(Some(update)) = updater.check().await {
        let _ = update.download_and_install(|_, _| {}, || {}).await;
        app.restart();
    }
    Ok(())
}