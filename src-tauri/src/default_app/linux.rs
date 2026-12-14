use super::*;
use std::collections::BTreeSet;

const HEADER: &str = "[Default Applications]";

// Keep the previous handlers as fallbacks. Never take over a choice the
// user changed externally when the checkbox is turned off.
fn defaults(text: &str, id: &str, types: &[&str], change: Option<bool>) -> (String, usize) {
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let mut selected = 0;
    let mut pending: BTreeSet<_> = types.iter().copied().collect();
    let mut inside = false;
    let mut insert = None;
    let mut out = Vec::new();
    for line in lines.drain(..) {
        if line.trim().starts_with('[') {
            if inside {
                insert = Some(out.len());
            }
            inside = line.trim() == HEADER;
        } else if inside {
            if let Some((mime, value)) = line.split_once('=') {
                let mime = mime.trim();
                if pending.remove(mime) {
                    let mut apps: Vec<_> = value
                        .split(';')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .collect();
                    let ours = apps.first() == Some(&id);
                    if change.unwrap_or(ours) {
                        selected += 1;
                    }
                    if change.is_some_and(|v| v != ours) {
                        apps.retain(|s| *s != id);
                        if change == Some(true) {
                            apps.insert(0, id);
                        }
                        if !apps.is_empty() {
                            out.push(format!("{mime}={};", apps.join(";")));
                        }
                        continue;
                    }
                }
            }
        }
        out.push(line);
    }
    if change == Some(true) && !pending.is_empty() {
        if !inside && insert.is_none() {
            out.push(HEADER.into());
        }
        selected += pending.len();
        let i = insert.unwrap_or(out.len());
        out.splice(i..i, pending.into_iter().map(|t| format!("{t}={id};")));
    }
    let mut body = out.join(eol);
    if !body.is_empty() {
        body.push_str(eol);
    }
    (body, selected)
}

#[cfg_attr(test, allow(dead_code))]
pub fn default_editor(change: Option<bool>) -> Result<Value, String> {
    use std::io::Write;
    let _lock = QUEUE.lock().map_err(|e| e.to_string())?;
    let mut dirs = vec![dirs::data_dir().ok_or("Missing data directory")?];
    dirs.extend(std::env::split_paths(
        &std::env::var_os("XDG_DATA_DIRS").unwrap_or_else(|| "/usr/local/share:/usr/share".into()),
    ));
    let registration = dirs
        .into_iter()
        .filter(|d| d.is_absolute())
        .flat_map(|d| {
            fs::read_dir(d.join("applications"))
                .into_iter()
                .flatten()
                .flatten()
        })
        .find_map(|entry| {
            let id = entry.file_name().into_string().ok()?;
            let lower = id.to_ascii_lowercase();
            if !lower.contains("markflow")
                || !lower.ends_with(".desktop")
                || id.contains([';', '\n'])
            {
                return None;
            }
            let body = fs::read_to_string(entry.path()).ok()?;
            if !body
                .lines()
                .any(|l| l.starts_with("Exec=") && l.contains("markflow-tauri"))
            {
                return None;
            }
            Some((id, body))
        })
        .ok_or("Install the MarkFlow desktop entry first")?;
    let (id, body) = registration;
    let available = body
        .lines()
        .find_map(|l| l.strip_prefix("MimeType="))
        .ok_or("Missing MIME types")?;
    let assoc: Value =
        serde_json::from_str(include_str!("../../../src/shared/file-associations.json")).unwrap();
    let types: Vec<_> = available
        .split(';')
        .filter(|t| assoc["linux"].as_array().unwrap().iter().any(|v| v == *t))
        .collect();
    if types.is_empty() {
        return Err("No registered types".into());
    }
    let dir = dirs::config_dir().ok_or("Missing config directory")?;
    let path = std::env::var("XDG_CURRENT_DESKTOP")
        .unwrap_or_default()
        .to_lowercase()
        .split(':')
        .filter(|name| {
            name.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        })
        .map(|name| dir.join(format!("{name}-mimeapps.list")))
        .find(|p| p.is_file())
        .unwrap_or_else(|| dir.join("mimeapps.list"));
    let text = match fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.to_string()),
    };
    let (next, selected) = defaults(&text, &id, &types, change);
    if change.is_some() && next != text {
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let mut tmp = tempfile::NamedTempFile::new_in(&dir).map_err(|e| e.to_string())?;
        tmp.write_all(next.as_bytes()).map_err(|e| e.to_string())?;
        tmp.persist(path).map_err(|e| e.to_string())?;
    }
    Ok(json!({"selected":selected,"total":types.len()}))
}

#[test]
fn preserves_fallbacks_and_other_sections() {
    let text="[Default Applications]\ntext/plain=old.desktop;\n[Added Associations]\ntext/plain=test.desktop;\n";
    let change = |s: &str, v| {
        defaults(
            s,
            "MarkFlow.desktop",
            &["text/plain", "text/markdown"],
            Some(v),
        )
    };
    let (next, n) = change(text, true);
    assert_eq!(n, 2);
    assert_eq!(change(&next, true).0, next);
    assert_eq!(change(&next, false).0, text);
}
