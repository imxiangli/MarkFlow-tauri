// Electron's incremental manifests cannot be applied to a Tauri bundle.
use crate::app_state::SharedState;
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::sync::LazyLock;
use tauri::{AppHandle, Emitter, Manager, Url};
use tauri_plugin_updater::{Update, UpdaterExt};

const KEY: &str = match option_env!("MARKFLOW_UPDATE_PUBKEY") {
    Some(k) => k,
    None => "",
};
const DEFAULT: &str = match option_env!("MARKFLOW_UPDATE_URL") {
    Some(url) => url,
    None => "",
};
const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Default)]
struct Channel {
    generation: u64,
    ui: Value,
    candidate: Option<Update>,
    package: Option<Vec<u8>>,
    requested: bool,
    installing: bool,
}
static CHANNEL: LazyLock<Mutex<Channel>> = LazyLock::new(Default::default);
static JOB: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn endpoint(source: &str, key: &str) -> Option<Url> {
    if key.trim().is_empty() {
        return None;
    }
    let url = Url::parse(source.trim()).ok()?;
    (url.scheme() == "https"
        && url.has_host()
        && url.username().is_empty()
        && url.password().is_none())
    .then_some(url)
}
fn source(app: &AppHandle) -> String {
    let custom = app.state::<SharedState>().store.settings().update_url;
    if custom.trim().is_empty() {
        DEFAULT.to_string()
    } else {
        custom
    }
}
pub fn get_state() -> Value {
    CHANNEL.lock().ui.clone()
}
fn notify(app: &AppHandle) {
    let _ = app.emit("mf:update-state", get_state());
}
pub fn reset(app: &AppHandle) {
    // Debian/RPM installs must stay under their package manager.
    #[cfg(target_os = "linux")]
    let supported = app.env().appimage.is_some();
    #[cfg(not(target_os = "linux"))]
    let supported = true;
    let enabled = supported && !cfg!(debug_assertions) && endpoint(&source(app), KEY).is_some();
    let mut ch = CHANNEL.lock();
    if ch.installing {
        return;
    }
    *ch = Channel {
        generation: ch.generation + 1,
        ui: json!({
            "currentVersion":VERSION,"baseVersion":VERSION,"hot":false,
            "status":if enabled{"idle"}else{"disabled"},
            "disabledReason":if cfg!(debug_assertions){"dev"}else{"no-url"},
            "source":DEFAULT
        }),
        ..Default::default()
    };
    drop(ch);
    notify(app);
}
pub fn initialize(app: &AppHandle) {
    reset(app);
    if app
        .state::<SharedState>()
        .store
        .settings()
        .auto_check_updates
        && get_state()["status"] == "idle"
    {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            let _ = check(&app).await;
        });
    }
}
fn publish(app: &AppHandle, generation: u64, patch: Value) {
    let mut ch = CHANNEL.lock();
    if ch.generation != generation {
        return;
    }
    ch.ui
        .as_object_mut()
        .unwrap()
        .extend(patch.as_object().unwrap().clone());
    drop(ch);
    notify(app);
}

pub async fn check(app: &AppHandle) -> Result<Value, String> {
    let Ok(_guard) = JOB.try_lock() else {
        return Ok(get_state());
    };
    let generation = {
        let mut ch = CHANNEL.lock();
        if ch.ui["status"] == "disabled" || ch.requested || ch.installing {
            return Ok(ch.ui.clone());
        }
        ch.candidate = None;
        ch.package = None;
        ch.generation
    };
    let Some(url) = endpoint(&source(app), KEY) else {
        return Ok(get_state());
    };
    publish(
        app,
        generation,
        json!({"status":"checking","error":null,"latestVersion":null,"notes":null,"total":0,"downloaded":0}),
    );
    let result = async {
        app.updater_builder()
            .pubkey(KEY.trim())
            .endpoints(vec![url])?
            .timeout(std::time::Duration::from_secs(90))
            .build()?
            .check()
            .await
    }
    .await;
    publish(
        app,
        generation,
        json!({"lastChecked":chrono::Utc::now().timestamp_millis()}),
    );
    match result {
        Err(e) => publish(
            app,
            generation,
            json!({"status":"error","error":e.to_string()}),
        ),
        Ok(None) => publish(app, generation, json!({"status":"up-to-date"})),
        Ok(Some(update)) => {
            if update.download_url.scheme() != "https" {
                publish(
                    app,
                    generation,
                    json!({"status":"error","error":"HTTPS download required"}),
                );
                return Ok(get_state());
            }
            let patch =
                json!({"status":"available","latestVersion":update.version,"notes":update.body});
            {
                let mut ch = CHANNEL.lock();
                if ch.generation != generation {
                    return Ok(ch.ui.clone());
                }
                ch.candidate = Some(update);
            }
            publish(app, generation, patch);
            if app
                .state::<SharedState>()
                .store
                .settings()
                .auto_download_updates
            {
                fetch(app, generation).await;
            }
        }
    }
    Ok(get_state())
}

pub async fn download(app: &AppHandle) -> Result<Value, String> {
    let Ok(_guard) = JOB.try_lock() else {
        return Ok(get_state());
    };
    let generation = CHANNEL.lock().generation;
    fetch(app, generation).await;
    Ok(get_state())
}
async fn fetch(app: &AppHandle, generation: u64) {
    let update = {
        let ch = CHANNEL.lock();
        if ch.generation != generation || ch.ui["status"] != "available" {
            return;
        }
        ch.candidate.clone().unwrap()
    };
    publish(
        app,
        generation,
        json!({"status":"downloading","downloaded":0}),
    );
    let mut received = 0usize;
    let mut last = std::time::Instant::now();
    // The plugin verifies the signature before download returns bytes.
    match update
        .download(
            |size, total| {
                received += size;
                if last.elapsed().as_millis() > 100 {
                    publish(
                        app,
                        generation,
                        json!({"downloaded":received,"total":total}),
                    );
                    last = std::time::Instant::now();
                }
            },
            || {},
        )
        .await
    {
        Err(e) => publish(
            app,
            generation,
            json!({"status":"error","error":e.to_string()}),
        ),
        Ok(bytes) => {
            {
                let mut ch = CHANNEL.lock();
                if ch.generation != generation {
                    return;
                }
                ch.package = Some(bytes);
            }
            publish(
                app,
                generation,
                json!({"status":"ready","downloaded":received,"total":received}),
            );
        }
    }
}

pub fn request_install(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<SharedState>();
    if *state.quitting.lock() {
        return Ok(());
    }
    {
        let mut ch = CHANNEL.lock();
        if ch.ui["status"] != "ready" || ch.package.is_none() || ch.requested {
            return Ok(());
        }
        ch.requested = true;
    }
    crate::windows::request_quit(app, &state);
    Ok(())
}
pub fn cancel_install() {
    CHANNEL.lock().requested = false;
}

// ExitRequested follows destruction of the last window, after every save
// prompt has been accepted. Do not initiate another network request here.
pub fn finish_if_requested(app: &AppHandle) -> bool {
    let mut ch = CHANNEL.lock();
    if ch.installing {
        return true;
    }
    if !ch.requested {
        return false;
    }
    let state = app.state::<SharedState>();
    if !state.windows.lock().is_empty() {
        return true;
    }
    ch.installing = true;
    ch.requested = false;
    let update = ch.candidate.take().unwrap();
    let bytes = ch.package.take().unwrap();
    let generation = ch.generation;
    drop(ch);
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || match update.install(bytes) {
        Ok(()) => app.restart(),
        Err(e) => {
            CHANNEL.lock().installing = false;
            *app.state::<SharedState>().quitting.lock() = false;
            publish(
                &app,
                generation,
                json!({"status":"error","error":e.to_string()}),
            );
            crate::windows::reopen(&app);
        }
    });
    true
}

#[test]
fn requires_https_and_a_key() {
    assert!(endpoint("https://example.org/latest.json", "").is_none());
    assert!(endpoint("http://example.org", "key").is_none());
    assert!(endpoint("github:repo/name", "key").is_none());
    assert!(endpoint("https://example.org/latest.json", "key").is_some());
}
