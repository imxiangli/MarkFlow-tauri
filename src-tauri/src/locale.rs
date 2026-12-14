use crate::store::Settings;
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::OnceLock;

static I18N: OnceLock<Value> = OnceLock::new();
static COMMANDS: OnceLock<Vec<CommandDef>> = OnceLock::new();

#[derive(Debug, Clone, Deserialize)]
pub struct CommandDef {
    pub id: String,
    pub label: String,
    #[serde(default, rename = "labelVars")]
    pub label_vars: Option<HashMap<String, serde_json::Value>>,
    pub mac: Option<String>,
    pub other: Option<String>,
    #[serde(default)]
    pub native: Option<bool>,
    #[serde(default)]
    pub hidden: Option<bool>,
}

fn i18n_json() -> &'static Value {
    I18N.get_or_init(|| serde_json::from_str(include_str!("../resources/i18n.json")).expect("i18n.json"))
}

pub fn command_defs() -> &'static [CommandDef] {
    COMMANDS
        .get_or_init(|| serde_json::from_str(include_str!("../resources/commands.json")).expect("commands.json"))
        .as_slice()
}

pub fn resolve_locale(settings: &Settings) -> &'static str {
    match settings.language.as_str() {
        "zh-CN" => "zh-CN",
        "en" => "en",
        _ => {
            let sys = sys_locale::get_locale().unwrap_or_else(|| "en-US".into());
            if sys.to_lowercase().starts_with("zh") {
                "zh-CN"
            } else {
                "en"
            }
        }
    }
}

pub fn tr(locale: &str, key: &str, vars: Option<&HashMap<String, serde_json::Value>>) -> String {
    let table = i18n_json()
        .get(locale)
        .or_else(|| i18n_json().get("en"))
        .and_then(|v| v.as_object());
    let mut s = table
        .and_then(|t| t.get(key))
        .and_then(|v| v.as_str())
        .unwrap_or(key)
        .to_string();
    if let Some(vars) = vars {
        for (k, v) in vars {
            let rep = match v {
                Value::Number(n) => n.to_string(),
                Value::String(s) => s.clone(),
                _ => v.to_string(),
            };
            s = s.replace(&format!("{{{k}}}"), &rep);
        }
    }
    s
}

pub fn cmd_def(id: &str) -> Option<&'static CommandDef> {
    command_defs().iter().find(|c| c.id == id)
}

pub fn key_of(id: &str, mac: bool) -> Option<&str> {
    let c = cmd_def(id)?;
    if mac {
        c.mac.as_deref()
    } else {
        c.other.as_deref()
    }
}

pub fn is_chord(key: &str) -> bool {
    key.contains(' ')
}

pub fn to_accelerator(key: Option<&str>) -> Option<String> {
    let k = key?;
    if is_chord(k) {
        None
    } else {
        Some(k.to_string())
    }
}

const MAC_SYMBOLS: &[(&str, &str)] = &[("Ctrl", "⌃"), ("Alt", "⌥"), ("Shift", "⇧"), ("Cmd", "⌘")];
const MAC_KEYS: &[(&str, &str)] = &[
    ("Up", "↑"),
    ("Down", "↓"),
    ("Left", "←"),
    ("Right", "→"),
    ("Enter", "↩"),
    ("Backspace", "⌫"),
    ("Delete", "⌦"),
    ("Escape", "⎋"),
    ("Tab", "⇥"),
    ("PageUp", "⇞"),
    ("PageDown", "⇟"),
    ("Space", "Space"),
];

pub fn display_key(key: &str, mac: bool) -> String {
    if !mac {
        return key.to_string();
    }
    key.split(' ')
        .map(|stroke| {
            let mut parts: Vec<&str> = stroke.split('+').collect();
            let k = parts.pop().unwrap_or(stroke);
            let mods: String = parts
                .iter()
                .map(|m| MAC_SYMBOLS.iter().find(|(a, _)| a == m).map(|(_, b)| *b).unwrap_or(m))
                .collect();
            let key_sym = MAC_KEYS.iter().find(|(a, _)| *a == k).map(|(_, b)| *b).unwrap_or(k);
            format!("{mods}{key_sym}")
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn cmd_label(locale: &str, id: &str, mac: bool) -> String {
    let Some(def) = cmd_def(id) else {
        return id.to_string();
    };
    let mut text = tr(locale, &def.label, def.label_vars.as_ref());
    let key = key_of(id, mac);
    let hint_key = if def.native.unwrap_or(false) || key.map(is_chord).unwrap_or(false) {
        key
    } else {
        None
    };
    if let Some(hk) = hint_key {
        let hint = display_key(hk, mac);
        if !hint.is_empty() {
            text.push_str("    ");
            text.push_str(&hint);
        }
    }
    text
}

#[test]
fn all_numbered_commands_are_localized() {
    let mut count = 0;
    for def in command_defs() {
        if let Some(vars) = &def.label_vars {
            count += 1;
            for locale in ["zh-CN", "en"] {
                let label = cmd_label(locale, &def.id, true);
                assert!(!label.contains("{n}") && label.contains(&vars["n"].to_string()), "{label}");
            }
        }
    }
    assert_eq!(count, 24);
}
