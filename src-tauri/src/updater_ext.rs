// One updater per process. Every window observes the same download and participates
// in the normal save-before-close flow before the verified package can be installed.
use crate::app_state::{SharedState, WindowCtx};
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, Url};
use tauri_plugin_updater::{Update, UpdaterExt};

const FIRST_CHECK: Duration = Duration::from_secs(10);
const CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Check {
    Scheduled,
    Manual,
    // Refresh the offer before downloading in case a newer release appeared.
    Install,
}

#[derive(Default)]
struct Channel {
    generation: u64,
    ui: Value,
    endpoint: Option<Url>,
    checking: Option<Check>,
    candidate: Option<Update>,
    package: Option<Vec<u8>>,
    idle_windows: HashSet<String>,
    requested: bool,
    installing: bool,
}

impl Channel {
    fn patch(&mut self, patch: Value) {
        self.ui
            .as_object_mut()
            .unwrap()
            .extend(patch.as_object().unwrap().clone());
    }

    fn begin(&mut self, mode: Check) -> bool {
        if self.requested
            || self.installing
            || !matches!(
                self.ui["status"].as_str(),
                Some("idle" | "error" | "available" | "up-to-date")
            )
            || (mode == Check::Install && self.candidate.is_none())
        {
            return false;
        }
        // A click during a silent check takes over the in-flight request.
        let start = self.checking.is_none();
        if start || (self.checking == Some(Check::Scheduled) && mode != Check::Scheduled) {
            self.checking = Some(mode);
            if mode != Check::Scheduled {
                self.patch(json!({"status":"checking","error":null}));
            }
        }
        start
    }

    fn finish_check(
        &mut self,
        result: Result<Option<Update>, String>,
        auto_download: bool,
        checked: i64,
    ) -> Option<(Update, Check)> {
        let mode = self.checking.take()?;
        self.ui["lastChecked"] = json!(checked);
        let update = match result {
            Ok(Some(update)) => update,
            // Reuse the offer if a refresh failed. Download still verifies its signature.
            _ if mode == Check::Install => self.candidate.clone()?,
            _ if mode == Check::Scheduled => return None,
            Ok(None) => {
                self.candidate = None;
                self.patch(json!({"status":"up-to-date","latestVersion":null,"notes":null}));
                return None;
            }
            Err(error) => {
                self.candidate = None;
                self.patch(
                    json!({"status":"error","error":error,"latestVersion":null,"notes":null}),
                );
                return None;
            }
        };
        let download = mode != Check::Scheduled || auto_download;
        self.patch(json!({
            "status": if download {"downloading"} else {"available"},
            "latestVersion":update.version, "notes":update.body, "error":null,
            "downloaded":0, "total":null,
        }));
        self.candidate = Some(update.clone());
        download.then_some((update, mode))
    }

    fn all_idle(&self, windows: &HashMap<String, WindowCtx>) -> bool {
        self.ui["autoRestart"] == true
            && !windows.is_empty()
            && windows.iter().all(|(label, ctx)| {
                ctx.ready && !ctx.allow_close && self.idle_windows.contains(label)
            })
    }

    fn cancel(&mut self) {
        if self.requested {
            self.requested = false;
            self.patch(json!({"status":"ready","autoRestart":false}));
        }
    }
}

static CHANNEL: LazyLock<Mutex<Channel>> = LazyLock::new(Default::default);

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

fn config(app: &AppHandle) -> (&str, &str) {
    let updater = &app.config().plugins.0["updater"];
    let key = option_env!("MARKFLOW_UPDATE_PUBKEY")
        .unwrap_or_else(|| updater["pubkey"].as_str().unwrap_or_default());
    let url = option_env!("MARKFLOW_UPDATE_URL")
        .unwrap_or_else(|| updater["endpoints"][0].as_str().unwrap_or_default());
    (key.trim(), url.trim())
}

fn source(app: &AppHandle) -> Option<Url> {
    let (key, default) = config(app);
    let custom = app.state::<SharedState>().store.settings().update_url;
    endpoint(
        if custom.trim().is_empty() {
            default
        } else {
            &custom
        },
        key,
    )
}

pub fn get_state() -> Value {
    CHANNEL.lock().ui.clone()
}

fn notify(app: &AppHandle) {
    let _ = app.emit("mf:update-state", get_state());
}

pub fn reset(app: &AppHandle) {
    #[cfg(target_os = "linux")]
    let supported = app.env().appimage.is_some();
    #[cfg(not(target_os = "linux"))]
    let supported = true;
    let endpoint = source(app);
    let reason = if cfg!(debug_assertions) {
        Some("dev")
    } else if !supported {
        Some("package-manager")
    } else if endpoint.is_none() {
        Some("no-url")
    } else {
        None
    };
    let mut ch = CHANNEL.lock();
    if ch.requested || ch.installing {
        return;
    }
    *ch = Channel {
        generation: ch.generation + 1,
        endpoint,
        ui: json!({
            "currentVersion":app.package_info().version.to_string(),
            "status":if reason.is_none() {"idle"} else {"disabled"},
            "disabledReason":reason, "source":config(app).1,
        }),
        ..Default::default()
    };
    drop(ch);
    notify(app);
}

pub fn initialize(app: &AppHandle) {
    reset(app);
    if cfg!(debug_assertions) || get_state()["disabledReason"] == "package-manager" {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let mut timer =
            tokio::time::interval_at(tokio::time::Instant::now() + FIRST_CHECK, CHECK_INTERVAL);
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            timer.tick().await;
            if app
                .state::<SharedState>()
                .store
                .settings()
                .auto_check_updates
            {
                run_check(&app, Check::Scheduled).await;
            }
        }
    });
}

fn publish(app: &AppHandle, generation: u64, patch: Value) {
    let mut ch = CHANNEL.lock();
    if ch.generation != generation {
        return;
    }
    ch.patch(patch);
    drop(ch);
    notify(app);
}

pub async fn check(app: &AppHandle) -> Result<Value, String> {
    run_check(app, Check::Manual).await;
    Ok(get_state())
}

pub async fn download(app: &AppHandle) -> Result<Value, String> {
    run_check(app, Check::Install).await;
    Ok(get_state())
}

async fn run_check(app: &AppHandle, mode: Check) {
    let (generation, url, start) = {
        let mut ch = CHANNEL.lock();
        let Some(url) = ch.endpoint.clone() else {
            return;
        };
        let start = ch.begin(mode);
        if !start && ch.checking != Some(mode) {
            return;
        }
        (ch.generation, url, start)
    };
    if mode != Check::Scheduled {
        notify(app);
    }
    if !start {
        return;
    }
    let result = async {
        app.updater_builder()
            .pubkey(config(app).0)
            .endpoints(vec![url])?
            .timeout(Duration::from_secs(90))
            .build()?
            .check()
            .await
    }
    .await
    .map_err(|e| e.to_string())
    .and_then(|update| {
        if update
            .as_ref()
            .is_some_and(|u| u.download_url.scheme() != "https")
        {
            Err("HTTPS download required".to_string())
        } else {
            Ok(update)
        }
    });
    let settings = app.state::<SharedState>().store.settings();
    let checked = chrono::Utc::now().timestamp_millis();
    let download = {
        let mut ch = CHANNEL.lock();
        if ch.generation != generation {
            return;
        }
        ch.finish_check(
            result,
            settings.auto_check_updates && settings.auto_download_updates,
            checked,
        )
    };
    notify(app);
    if let Some((update, mode)) = download {
        fetch(app, generation, update, mode).await;
    } else if get_state()["status"] == "up-to-date" {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_secs(3)).await;
            let mut ch = CHANNEL.lock();
            if ch.ui["status"] == "up-to-date" && ch.ui["lastChecked"] == checked {
                ch.ui["status"] = json!("idle");
                drop(ch);
                notify(&app);
            }
        });
    }
}

async fn fetch(app: &AppHandle, generation: u64, update: Update, mode: Check) {
    let mut received = 0usize;
    let mut last = Instant::now();
    // The plugin verifies the package and its signed version before returning bytes.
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
                    last = Instant::now();
                }
            },
            || {},
        )
        .await
    {
        Err(e) => publish(
            app,
            generation,
            json!({
                "status":"available","error":e.to_string(),"downloaded":0,"total":null,
            }),
        ),
        Ok(bytes) => {
            {
                let mut ch = CHANNEL.lock();
                if ch.generation != generation {
                    return;
                }
                ch.package = Some(bytes);
                ch.patch(
                    json!({"status":"ready","downloaded":received,"total":received,
                    "autoRestart":mode == Check::Manual,"generation":generation}),
                );
            }
            notify(app);
            if mode == Check::Install {
                let _ = request_install(app);
            }
        }
    }
}

pub fn report_idle(app: &AppHandle, label: &str, generation: u64, idle: bool) {
    let mut ch = CHANNEL.lock();
    if ch.generation != generation || ch.ui["autoRestart"] != true {
        return;
    }
    if idle {
        ch.idle_windows.insert(label.to_string());
    } else {
        ch.idle_windows.remove(label);
    }
    drop(ch);
    if idle {
        restart_if_idle(app);
    }
}

pub fn restart_if_idle(app: &AppHandle) {
    let state = app.state::<SharedState>();
    if CHANNEL.lock().all_idle(&state.windows.lock()) {
        let _ = request_install(app);
    }
}

pub fn request_install(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<SharedState>();
    if state.quitting.lock().is_some() {
        return Ok(());
    }
    {
        let mut ch = CHANNEL.lock();
        if ch.ui["status"] != "ready" || ch.package.is_none() || ch.requested {
            return Ok(());
        }
        ch.requested = true;
        ch.patch(json!({"status":"restarting","autoRestart":false}));
    }
    notify(app);
    crate::windows::request_quit(app, &state);
    Ok(())
}

pub fn cancel_install(app: &AppHandle) {
    let mut ch = CHANNEL.lock();
    if ch.requested {
        ch.cancel();
        drop(ch);
        notify(app);
    }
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
            *app.state::<SharedState>().quitting.lock() = None;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requires_https_and_a_key() {
        assert!(endpoint("https://example.org/latest.json", "").is_none());
        assert!(endpoint("http://example.org", "key").is_none());
        assert!(endpoint("https://name:pass@example.org", "key").is_none());
        assert!(endpoint("https://example.org/latest.json", "key").is_some());
    }

    #[test]
    fn manual_check_can_take_over_a_silent_check() {
        let mut ch = Channel {
            ui: json!({"status":"idle"}),
            ..Default::default()
        };
        assert!(ch.begin(Check::Scheduled));
        assert_eq!(ch.ui["status"], "idle");
        assert!(!ch.begin(Check::Manual));
        assert_eq!(ch.ui["status"], "checking");
        assert_eq!(ch.checking, Some(Check::Manual));
        for status in ["disabled", "downloading", "ready", "restarting"] {
            let mut ch = Channel {
                ui: json!({"status":status}),
                ..Default::default()
            };
            assert!(!ch.begin(Check::Scheduled));
            assert!(!ch.begin(Check::Manual));
            assert!(ch.checking.is_none());
        }
    }

    #[test]
    fn only_manual_checks_report_errors_or_no_update() {
        let mut ch = Channel {
            ui: json!({"status":"idle"}),
            ..Default::default()
        };
        assert!(ch.begin(Check::Scheduled));
        ch.finish_check(Ok(None), false, 1);
        assert_eq!(ch.ui["status"], "idle");
        assert!(ch.begin(Check::Scheduled));
        ch.finish_check(Err("offline".into()), false, 2);
        assert_eq!(ch.ui["status"], "idle");
        assert!(ch.begin(Check::Manual));
        ch.finish_check(Err("offline".into()), false, 3);
        assert_eq!(ch.ui["status"], "error");
        assert_eq!(ch.ui["error"], "offline");
        assert!(ch.begin(Check::Manual));
        ch.finish_check(Ok(None), false, 4);
        assert_eq!(ch.ui["status"], "up-to-date");
        assert!(ch.ui["error"].is_null());
        assert_eq!(ch.ui["lastChecked"], 4);
    }

    #[test]
    fn restart_needs_every_window_and_cancel_keeps_the_download() {
        let mut ch = Channel {
            ui: json!({"status":"ready","autoRestart":true}),
            package: Some(vec![1, 2, 3]),
            ..Default::default()
        };
        let mut windows = HashMap::new();
        assert!(!ch.all_idle(&windows));
        for label in ["main", "second"] {
            windows.insert(
                label.to_string(),
                WindowCtx {
                    ready: true,
                    ..Default::default()
                },
            );
        }
        ch.idle_windows.insert("main".into());
        assert!(!ch.all_idle(&windows));
        ch.idle_windows.insert("second".into());
        assert!(ch.all_idle(&windows));
        ch.requested = true;
        ch.cancel();
        assert_eq!(ch.ui["status"], "ready");
        assert_eq!(ch.package, Some(vec![1, 2, 3]));
        assert!(!ch.all_idle(&windows));
    }
}
