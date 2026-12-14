use serde::Deserialize;
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Mutex;
use tauri::AppHandle;
use tauri_plugin_shell::ShellExt;

const BUNDLE_ID: &str = "com.markflow.tauri";
const ALL_ROLES: u32 = 0xffffffff;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MacAssociations {
    markdown_extensions: Vec<String>,
    extensions: Vec<String>,
    types: Vec<String>,
    imported_types: Vec<ImportedType>,
}

#[derive(Deserialize)]
struct ImportedType {
    id: String,
    extensions: Vec<String>,
}

#[derive(Deserialize)]
struct FileAssociations {
    mac: MacAssociations,
}

static QUEUE: Mutex<()> = Mutex::new(());

fn associations() -> &'static MacAssociations {
    static ONCE: std::sync::OnceLock<MacAssociations> = std::sync::OnceLock::new();
    ONCE.get_or_init(|| {
        serde_json::from_str::<FileAssociations>(include_str!("../../src/shared/file-associations.json"))
            .expect("associations")
            .mac
    })
}

fn backup_file() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("com.markflow.tauri")
        .join("previous-default-editors.json")
}

fn run_mac_script(body: &str) -> Result<String, String> {
    let script = format!(
        r#"
    ObjC.import('AppKit');
    ObjC.import('CoreServices');
    ObjC.bindFunction('UTTypeCreateAllIdentifiersForTag', ['id', ['id', 'id', 'id']]);
    ObjC.bindFunction('LSCopyDefaultRoleHandlerForContentType', ['id', ['id', 'unsigned int']]);
    ObjC.bindFunction('LSSetDefaultRoleHandlerForContentType', ['int', ['id', 'unsigned int', 'id']]);
    function defaultHandler(type) {{
      return ObjC.unwrap($.LSCopyDefaultRoleHandlerForContentType($(type), {ALL_ROLES})) || null;
    }}
    {body}
  "#
    );
    let out = Command::new("/usr/bin/osascript")
        .args(["-l", "JavaScript", "-e", &script])
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(if err.is_empty() {
            "osascript failed".into()
        } else {
            err.trim().into()
        });
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

pub fn get_default_editor() -> Result<Value, String> {
    #[cfg(target_os = "macos")]
    {
        let _guard = QUEUE.lock().map_err(|e| e.to_string())?;
        return mac_default_editor(None);
    }
    #[cfg(target_os = "linux")]
    {
        return linux::default_editor(None);
    }
    #[cfg(target_os = "windows")]
    {
        return Ok(json!({ "selected": 0, "total": 0 }));
    }
}

pub fn set_default_editor(enabled: bool) -> Result<Value, String> {
    #[cfg(target_os = "macos")]
    {
        let _guard = QUEUE.lock().map_err(|e| e.to_string())?;
        return mac_default_editor(Some(enabled));
    }
    #[cfg(target_os = "linux")]
    return linux::default_editor(Some(enabled));
    #[cfg(target_os = "windows")]
    {
        let _ = enabled;
        Ok(json!({ "selected": 0, "total": 0 }))
    }
}

pub async fn open_default_apps_settings(app: &AppHandle) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let _ = app
            .shell()
            .command("open")
            .arg("x-apple.systempreferences:com.apple.preference.extensions?Extensions")
            .spawn();
    }
    #[cfg(target_os = "windows")]
    {
        Command::new("explorer.exe").arg("ms-settings:defaultapps").spawn().map_err(|e|e.to_string())?;
    }
    #[cfg(target_os = "linux")]
    return Err("Use the desktop's Preferred Applications settings".into());
    Ok(())
}

#[cfg(target_os = "macos")]
fn mac_default_editor(enabled: Option<bool>) -> Result<Value, String> {
    let assoc = associations();
    let mut all_types = assoc.types.clone();
    all_types.extend(assoc.imported_types.iter().map(|t| t.id.clone()));
    let types_json = serde_json::to_string(&all_types).map_err(|e| e.to_string())?;
    let ext_list: Vec<String> = assoc
        .markdown_extensions
        .iter()
        .chain(assoc.extensions.iter())
        .cloned()
        .chain(assoc.imported_types.iter().flat_map(|t| t.extensions.clone()))
        .collect();
    let ext_json = serde_json::to_string(&ext_list).map_err(|e| e.to_string())?;

    let status_out = run_mac_script(&format!(
        r#"
    var types = {types_json};
    var extensions = {ext_json};
    extensions.forEach(function (extension) {{
      var matches = ObjC.deepUnwrap($.UTTypeCreateAllIdentifiersForTag(
        $('public.filename-extension'), $(extension), $('public.text')
      ));
      types = types.concat(matches || []);
    }});
    var defaults = {{}};
    Array.from(new Set(types)).forEach(function (type) {{ defaults[type] = defaultHandler(type); }});
    JSON.stringify(defaults);
  "#,
        types_json = types_json,
        ext_json = ext_json
    ))?;
    let current: serde_json::Map<String, Value> = serde_json::from_str(&status_out).map_err(|e| e.to_string())?;

    if enabled.is_none() {
        let handlers: Vec<&str> = current
            .values()
            .filter_map(|v| v.as_str())
            .collect();
        let selected = handlers.iter().filter(|h| **h == BUNDLE_ID).count();
        return Ok(json!({ "selected": selected, "total": handlers.len() }));
    }
    let enabled = enabled.unwrap();
    let backup = backup_file();
    let mut previous: serde_json::Map<String, Value> = fs::read_to_string(&backup)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();

    let changes: Vec<(String, Option<String>)> = current
        .iter()
        .filter_map(|(t, v)| {
            let handler = v.as_str();
            let is_mine = handler == Some(BUNDLE_ID);
            if is_mine != enabled {
                Some((t.clone(), handler.map(String::from)))
            } else {
                None
            }
        })
        .collect();

    if enabled && !changes.is_empty() {
        for (t, handler) in &changes {
            if let Some(h) = handler {
                previous.insert(t.clone(), json!(h));
            }
        }
        if let Some(parent) = backup.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        fs::write(&backup, serde_json::to_string_pretty(&previous).unwrap()).map_err(|e| e.to_string())?;
    }

    if !changes.is_empty() {
        let targets: Vec<Value> = changes
            .iter()
            .map(|(t, current_handler)| {
                let restore = previous
                    .get(t)
                    .and_then(|v| v.as_str())
                    .unwrap_or("com.apple.TextEdit");
                json!({
                    "type": t,
                    "current": current_handler,
                    "handler": if enabled { BUNDLE_ID } else { restore }
                })
            })
            .collect();
        let targets_json = serde_json::to_string(&targets).map_err(|e| e.to_string())?;
        let fail_out = run_mac_script(&format!(
            r#"
      var failures = [];
      {targets_json}.forEach(function (entry) {{
        var type = entry.type, handler = entry.handler;
        if (defaultHandler(type) !== entry.current) return;
        if ({restore} && !ObjC.unwrap($.NSWorkspace.sharedWorkspace.URLForApplicationWithBundleIdentifier($(handler)).path)) {{
          handler = 'com.apple.TextEdit';
        }}
        var result = $.LSSetDefaultRoleHandlerForContentType($(type), {ALL_ROLES}, $(handler));
        if (result !== 0) failures.push(type + ' (' + result + ')');
      }});
      JSON.stringify(failures);
    "#,
            targets_json = targets_json,
            restore = if enabled { "false" } else { "true" }
        ))?;
        let failures: Vec<String> = serde_json::from_str(&fail_out).map_err(|e| e.to_string())?;
        if !failures.is_empty() {
            return Err(failures.join(", "));
        }
    }
    mac_default_editor(None)
}
#[cfg(any(test,target_os="linux"))]
mod linux;
