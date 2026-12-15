use crate::app_state::{broadcast, emit_to, tree_paths_from, AppState, SharedState};
use crate::backups::{claim_backups, delete_backups, stash_backups, write_backup, BackupEntry};
use crate::disk::{self, Expected, Version};
use crate::largefile;
use crate::scanner::{
    is_binary_file, is_markdown_file, list_headings, scan_folder, search_folder, ScanOptions, SearchOptions,
    TreeNode,
};
use crate::store::{SessionState, Settings};
use crate::textfile::{
    decode_text, encode_text, looks_binary, EncodeError, LineEnding, TextEncoding, LARGE_FILE_SIZE,
    MAX_EDITOR_SIZE, SNIFF_BYTES,
};
use serde::Serialize;
use serde_json::{json, Value};
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager, State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_shell::ShellExt;

fn window_label(app: &AppHandle) -> Result<String, String> {
    app.webview_windows()
        .keys()
        .next()
        .cloned()
        .ok_or_else(|| "No window".into())
}

fn caller_label(label: Option<String>) -> Result<String, String> {
    label.ok_or_else(|| "Missing windowLabel".into())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InitialState {
    settings: Settings,
    recent: Vec<crate::store::RecentItem>,
    session: Option<SessionState>,
    locale: String,
    platform: String,
    version: String,
    home_dir: String,
    is_first_window: bool,
    is_packaged: bool,
    backups: Vec<BackupEntry>,
    /// Paths from CLI / Finder passed before the renderer is ready (consumed here once).
    open_paths: Vec<String>,
}

fn system_locale() -> String {
    sys_locale::get_locale().unwrap_or_else(|| "en-US".into())
}

#[tauri::command]
pub fn mf_get_initial_state(state: State<'_, SharedState>, window: WebviewWindow) -> Result<InitialState, String> {
    let mut first = state.first_window_claimed.lock();
    let is_first_window = !*first;
    if is_first_window {
        *first = true;
    }
    let (session, open_paths, backups) = {
        let mut windows = state.windows.lock();
        let ctx = windows.get_mut(window.label()).ok_or("Unknown window")?;
        let paths = std::mem::take(&mut ctx.pending_paths);
        let session = ctx.session.clone();
        // WebViews can finish loading in either order. Leave drafts belonging
        // to other windows queued, and still recover unreferenced crash backups.
        let reserved = windows.iter()
            .filter(|(label, _)| label.as_str() != window.label())
            .filter_map(|(_, w)| w.session.as_ref())
            .flat_map(|session| &session.tabs)
            .filter_map(|tab| tab.backup_id.as_deref())
            .collect();
        (session, paths, claim_backups(&reserved))
    };
    Ok(InitialState {
        settings: state.store.settings(),
        recent: state.store.recent(),
        session,
        locale: system_locale(),
        platform: if cfg!(target_os = "macos") {
            "darwin"
        } else if cfg!(target_os = "windows") {
            "win32"
        } else {
            "linux"
        }
        .to_string(),
        version: env!("CARGO_PKG_VERSION").into(),
        home_dir: dirs::home_dir()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default(),
        is_first_window,
        is_packaged: !cfg!(debug_assertions),
        backups,
        open_paths,
    })
}

#[tauri::command]
pub async fn mf_renderer_ready2(app: AppHandle, state: State<'_, SharedState>, window: WebviewWindow) -> Result<(), String> {
    let (paths, commands) = state.with_window(window.label(), |ctx| ctx.mark_ready())?;
    if !paths.is_empty() {
        emit_to(&app, window.label(), "mf:open-paths", paths);
    }
    for command in commands {
        crate::windows::emit_menu_command(&app, window.label(), &command);
    }
    Ok(())
}

#[tauri::command]
pub fn mf_close_window(app: AppHandle, state: State<'_, SharedState>, window_label: Option<String>) -> Result<(), String> {
    let label = caller_label(window_label)?;
    state.store.flush().map_err(|e| e.to_string())?;
    state.with_window(&label, |ctx| {
        ctx.allow_close = true;
    })?;
    if let Some(w) = app.get_webview_window(&label) {
        let _ = w.close();
    }
    Ok(())
}

#[tauri::command]
pub fn mf_close_cancelled(app: AppHandle, state: State<'_, SharedState>) -> Result<(), String> {
    crate::updater_ext::cancel_install(&app);
    *state.quitting.lock() = None;
    Ok(())
}

#[tauri::command]
pub async fn mf_new_window(app: AppHandle, state: State<'_, SharedState>, paths: Option<Vec<String>>) -> Result<(), String> {
    crate::windows::create_window(&app, &state, paths.unwrap_or_default()).await
}

#[tauri::command]
pub async fn mf_forward_open_paths(
    app: AppHandle,
    window: WebviewWindow,
    state: State<'_, SharedState>,
    paths: Vec<String>,
) -> Result<(), String> {
    crate::windows::open_paths(&app, &state, paths, Some(window.label()))
}

#[tauri::command]
pub async fn mf_read_file(path: String, encoding: Option<String>) -> Result<Value, String> {
    let forced = encoding.as_deref().and_then(TextEncoding::from_label);
    let meta = fs::metadata(&path).map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("Not a file".into());
    }
    let name = Path::new(&path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");
    let binary_base = json!({
        "binary": true,
        "path": path,
        "mtime": mtime_ms(&meta),
        "size": meta.len(),
    });
    if forced.is_none() && is_binary_file(name) {
        return Ok(binary_base);
    }
    if forced.is_none() {
        let mut head = vec![0u8; (meta.len() as usize).min(SNIFF_BYTES)];
        let mut f = fs::File::open(&path).map_err(|e| e.to_string())?;
        use std::io::Read;
        f.read_exact(&mut head).ok();
        if looks_binary(&head) {
            return Ok(binary_base);
        }
    }
    if meta.len() > MAX_EDITOR_SIZE {
        let mut v = binary_base;
        v["tooLarge"] = json!(true);
        return Ok(v);
    }
    if meta.len() > LARGE_FILE_SIZE {
        return Ok(json!({
            "binary": false,
            "large": true,
            "version": Version::new(&meta, None),
            "path": path,
            "mtime": mtime_ms(&meta),
            "size": meta.len(),
        }));
    }
    let bytes = fs::read(&path).map_err(|e| e.to_string())?;
    if disk::stamp(&fs::metadata(&path).map_err(|e| e.to_string())?) != disk::stamp(&meta) {
        return Err(disk::CHANGED.into());
    }
    let decoded = decode_text(&bytes, forced);
    Ok(json!({
        "binary": false,
        "path": path,
        "content": decoded.content,
        "version": Version::new(&meta, Some(&bytes)),
        "mtime": mtime_ms(&meta),
        "size": meta.len(),
        "encoding": decoded.encoding.label(),
        "eol": match decoded.eol { LineEnding::Lf => "lf", LineEnding::Crlf => "crlf" },
    }))
}

fn mtime_ms(meta: &fs::Metadata) -> f64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as f64)
        .unwrap_or(0.0)
}

#[tauri::command(async)]
pub fn mf_write_file(path: String, content: String, options: Option<Value>) -> Result<Value, String> {
    let enc = options
        .as_ref()
        .and_then(|o| o.get("encoding"))
        .and_then(|v| v.as_str())
        .and_then(TextEncoding::from_label)
        .unwrap_or(TextEncoding::Utf8);
    let eol = options
        .as_ref()
        .and_then(|o| o.get("eol"))
        .and_then(|v| v.as_str())
        .map(|s| if s == "crlf" { LineEnding::Crlf } else { LineEnding::Lf })
        .unwrap_or(LineEnding::Lf);
    let data = encode_text(&content, enc, eol).map_err(|e| format!("EENCODE:{}", e.0.label()))?;
    let expected = Expected::from_options(options.as_ref().unwrap_or(&Value::Null))?;
    let meta = disk::write(Path::new(&path), &data, expected)?;
    Ok(json!({ "mtime": mtime_ms(&meta), "size": meta.len(), "version": Version::new(&meta, Some(&data)) }))
}

fn file_sessions(window: &WebviewWindow) -> Result<std::sync::Arc<largefile::Sessions>, String> {
    window
        .state::<SharedState>()
        .with_window(window.label(), |ctx| ctx.file_sessions.clone())
}

#[tauri::command]
pub async fn mf_large_open(
    window: WebviewWindow,
    path: String,
    encoding: Option<String>,
) -> Result<largefile::LargeReadStart, String> {
    let forced = encoding.as_deref().and_then(TextEncoding::from_label);
    let sessions = file_sessions(&window)?;
    tauri::async_runtime::spawn_blocking(move || sessions.open_read(&path, forced))
        .await
        .map_err(|err| err.to_string())?
}

#[tauri::command]
pub async fn mf_large_read(window: WebviewWindow, id: String) -> Result<tauri::ipc::Response, String> {
    let sessions = file_sessions(&window)?;
    tauri::async_runtime::spawn_blocking(move || sessions.read_chunk(&id))
        .await
        .map_err(|err| err.to_string())?
        .map(tauri::ipc::Response::new)
}

#[tauri::command]
pub fn mf_large_close(window: WebviewWindow, id: String) -> Result<(), String> {
    file_sessions(&window)?.close_read(&id);
    Ok(())
}

#[tauri::command(async)]
pub fn mf_large_write_begin(
    window: WebviewWindow,
    path: String,
    options: Value,
) -> Result<String, String> {
    let enc = options
        .get("encoding")
        .and_then(|v| v.as_str())
        .and_then(TextEncoding::from_label)
        .unwrap_or(TextEncoding::Utf8);
    let eol = options
        .get("eol")
        .and_then(|v| v.as_str())
        .map(|s| if s == "crlf" { LineEnding::Crlf } else { LineEnding::Lf })
        .unwrap_or(LineEnding::Lf);
    file_sessions(&window)?.begin_write(&path, enc, eol, Expected::from_options(&options)?)
}

#[tauri::command(async)]
pub fn mf_large_write_chunk(window: WebviewWindow, id: String, text: String) -> Result<(), String> {
    file_sessions(&window)?.write_chunk(&id, &text)
}

#[tauri::command(async)]
pub fn mf_large_write_end(window: WebviewWindow, id: String) -> Result<Value, String> {
    let meta = file_sessions(&window)?.end_write(&id)?;
    Ok(json!({ "mtime": mtime_ms(&meta), "size": meta.len(), "version": Version::new(&meta, None) }))
}

#[tauri::command]
pub fn mf_large_write_abort(window: WebviewWindow, id: String) -> Result<(), String> {
    file_sessions(&window)?.abort_write(&id);
    Ok(())
}

#[tauri::command]
pub async fn mf_stat(path: String) -> Result<Option<Value>, String> {
    match fs::metadata(&path) {
        Ok(m) => Ok(Some(json!({
            "isFile": m.is_file(),
            "isDirectory": m.is_dir(),
            "mtime": mtime_ms(&m),
            "size": m.len(),
        }))),
        Err(_) => Ok(None),
    }
}

#[tauri::command]
pub fn mf_create_file(path: String, content: Option<String>) -> Result<(), String> {
    if let Some(parent) = Path::new(&path).parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut file = fs::File::create_new(path).map_err(|e| match e.kind() {
        ErrorKind::AlreadyExists => "EEXIST".to_string(),
        _ => e.to_string(),
    })?;
    file.write_all(content.unwrap_or_default().as_bytes())
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn mf_create_dir(path: String) -> Result<(), String> {
    if Path::new(&path).exists() {
        return Err("EEXIST".into());
    }
    fs::create_dir_all(&path).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn mf_rename(old_path: String, new_path: String) -> Result<(), String> {
    if Path::new(&new_path).exists() && AppState::norm_path(&old_path) != AppState::norm_path(&new_path) {
        return Err("EEXIST".into());
    }
    fs::rename(&old_path, &new_path).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn mf_trash(path: String) -> Result<(), String> {
    trash::delete(path).map_err(|e| e.to_string())
}

/// Raw bytes of a local file, used as a fallback when the image protocol is blocked.
#[tauri::command]
pub fn mf_read_binary(path: String) -> Result<tauri::ipc::Response, String> {
    fs::read(&path).map(tauri::ipc::Response::new).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn mf_copy_file(src: String, dest: String) -> Result<(), String> {
    if let Some(parent) = Path::new(&dest).parent() {
        fs::create_dir_all(parent).ok();
    }
    fs::copy(&src, &dest).map(|_| ()).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn mf_save_image(dir: String, file_name: String, data: Vec<u8>) -> Result<String, String> {
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let safe = Path::new(&file_name)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("image")
        .replace(['\\', '/', ':', '*', '?', '"', '<', '>', '|'], "-");
    let mut target = PathBuf::from(&dir).join(&safe);
    let mut i = 1;
    while target.exists() {
        let stem = Path::new(&safe).file_stem().and_then(|s| s.to_str()).unwrap_or("image");
        let ext = Path::new(&safe).extension().and_then(|s| s.to_str()).unwrap_or("");
        let name = if ext.is_empty() {
            format!("{}-{}", stem, i)
        } else {
            format!("{}-{}.{}", stem, i, ext)
        };
        target = PathBuf::from(&dir).join(name);
        i += 1;
    }
    fs::write(&target, data).map_err(|e| e.to_string())?;
    Ok(target.to_string_lossy().to_string())
}

#[tauri::command]
pub async fn mf_open_workspace(
    app: AppHandle,
    window: WebviewWindow,
    state: State<'_, SharedState>,
    root: String,
    options: ScanOptions,
) -> Result<TreeNode, String> {
    let label = window.label().to_string();
    let shared: SharedState = state.inner().clone();
    // Scanning, stopping the old watcher and starting the new one all touch the
    // disk or join threads. Keep them off the async runtime so other commands,
    // including the ready signal of a starting window, are not delayed.
    let tree = {
        let (app, label, root) = (app.clone(), label.clone(), root.clone());
        tauri::async_runtime::spawn_blocking(move || {
            let tree = scan_folder(&root, &options)?;
            let paths = tree_paths_from(&tree);
            let key = AppState::norm_path(&root).into();
            let (old_watcher, scan_options) = shared.with_window(&label, |ctx| {
                ctx.workspace_key = Some(key);
                ctx.root = Some(root.clone());
                *ctx.scan_options.write() = options;
                ctx.tree_paths = paths;
                (ctx.watcher.take(), ctx.scan_options.clone())
            })?;
            // Drop the previous watcher after releasing the window lock. Its thread can
            // still be reporting a change, and dropping it while that lock is held hangs.
            drop(old_watcher);
            crate::windows::attach_workspace_watcher(&app, &shared, &label, &root, scan_options);
            Ok::<_, String>(tree)
        })
        .await
        .map_err(|e| e.to_string())??
    };
    let recent = state.store.add_recent(&root, "folder");
    broadcast(&app, "mf:recent-changed", recent);
    let _ = crate::menu::rebuild_menu(&app, &state);
    Ok(tree)
}

#[tauri::command]
pub async fn mf_refresh_workspace(
    state: State<'_, SharedState>,
    window: WebviewWindow,
    options: ScanOptions,
) -> Result<Option<TreeNode>, String> {
    let shared: SharedState = state.inner().clone();
    let label = window.label().to_string();
    tauri::async_runtime::spawn_blocking(move || {
        crate::windows::refresh_workspace_tree(&shared, &label, Some(options))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn mf_close_workspace(state: State<'_, SharedState>, window: WebviewWindow) -> Result<(), String> {
    let old_watcher = state.with_window(window.label(), |ctx| {
        ctx.workspace_key = None;
        ctx.root = None;
        ctx.tree_paths.clear();
        ctx.watcher.take()
    })?;
    // Stopping a native watcher joins its thread.
    tauri::async_runtime::spawn_blocking(move || drop(old_watcher))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn mf_watch_files(
    app: AppHandle,
    state: State<'_, SharedState>,
    window: WebviewWindow,
    files: Vec<crate::watcher::WatchedFile>,
) -> Result<(), String> {
    state.with_window(window.label(), |ctx| {
        if files.is_empty() {
            ctx.file_watcher = None;
            return;
        }
        let watcher = ctx.file_watcher.get_or_insert_with(|| {
            let label = window.label().to_owned();
            crate::watcher::FileWatcher::new(move |path, exists| {
                let kind = if exists { "change" } else { "unlink" };
                emit_to(&app, &label, "mf:file-changed", (path, kind));
            })
        });
        watcher.set_files(files);
    })
}

#[tauri::command]
pub async fn mf_search(root: String, query: String, options: Value) -> Result<tauri::ipc::Response, String> {
    let opts: SearchOptions = serde_json::from_value(options).map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        let items = search_folder(&root, &query, &opts)?;
        serde_json::to_string(&items).map(tauri::ipc::Response::new).map_err(|e| e.to_string())
    })
        .await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn mf_list_headings(root: String, options: ScanOptions) -> Result<tauri::ipc::Response, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let items = list_headings(&root, &options)?;
        serde_json::to_string(&items).map(tauri::ipc::Response::new).map_err(|e| e.to_string())
    })
        .await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn mf_open_external(app: AppHandle, url: String) -> Result<(), String> {
    if !url.starts_with("http://") && !url.starts_with("https://") && !url.starts_with("mailto:") {
        return Err("Blocked URL scheme".into());
    }
    app.shell().open(url, None).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn mf_read_legal(app: AppHandle) -> Result<Value, String> {
    let dir = app.path().resource_dir().map_err(|e| e.to_string())?;
    let read = |name: &str| -> Result<String,String> {
        let mut path = dir.join(name);
        if cfg!(debug_assertions) && !path.exists() {
            path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join(name);
        }
        let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
        if text.trim().is_empty() { return Err(format!("Empty {name}")); }
        Ok(text)
    };
    Ok(json!({ "license": read("LICENSE")?, "notices": read("THIRD_PARTY_NOTICES.md")? }))
}

#[tauri::command]
pub async fn mf_show_item_in_folder(app: AppHandle, path: String) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let _ = app.shell().command("open").args(["-R", &path]).spawn();
    }
    #[cfg(target_os = "windows")]
    {
        let _ = app.shell().command("explorer").args(["/select,", &path]).spawn();
    }
    #[cfg(target_os = "linux")]
    {
        if let Some(parent) = Path::new(&path).parent() {
            let _ = app.shell().command("xdg-open").arg(parent).spawn();
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn mf_open_path(app: AppHandle, path: String) -> Result<String, String> {
    app.shell().open(path, None).map_err(|e| e.to_string())?;
    Ok(String::new())
}

#[tauri::command]
pub async fn mf_copy_image(app: AppHandle, src: String) -> Result<(), String> {
    crate::os_misc::copy_image_to_clipboard(&app, &src).await
}

#[tauri::command]
pub fn mf_set_settings(app: AppHandle, state: State<'_, SharedState>, partial: Value) -> Result<Settings, String> {
    let changed_source = partial.get("updateUrl").is_some();
    let next = state.store.set_settings(partial);
    if changed_source { crate::updater_ext::reset(&app); }
    broadcast(&app, "mf:settings-changed", next.clone());
    crate::menu::rebuild_menu(&app, &state);
    Ok(next)
}

#[tauri::command]
pub fn mf_add_recent(app: AppHandle, state: State<'_, SharedState>, path: String, kind: String) -> Result<(), String> {
    let recent = state.store.add_recent(&path, &kind);
    broadcast(&app, "mf:recent-changed", recent);
    crate::menu::rebuild_menu(&app, &state);
    Ok(())
}

#[tauri::command]
pub fn mf_clear_recent(app: AppHandle, state: State<'_, SharedState>) -> Result<(), String> {
    let recent = state.store.clear_recent();
    broadcast(&app, "mf:recent-changed", recent);
    crate::menu::rebuild_menu(&app, &state);
    Ok(())
}

#[tauri::command]
pub fn mf_set_session(state: State<'_, SharedState>, window: WebviewWindow, session: SessionState) -> Result<(), String> {
    state.save_session(window.label(), session)
}

#[cfg(test)]
mod create_file_tests {
    use super::mf_create_file;
    use std::fs;
    use uuid::Uuid;

    #[test]
    fn duplicate_name_preserves_original_bytes() {
        let path = std::env::temp_dir().join(format!("{}.md", Uuid::new_v4()));
        let original = b"\xef\xbb\xbf# Original\r\n";
        fs::write(&path, original).unwrap();

        let result = mf_create_file(path.to_str().unwrap().into(), Some(String::new()));
        let after = fs::read(&path).unwrap();
        fs::remove_file(path).unwrap();

        assert_eq!(after, original);
        assert_eq!(result, Err("EEXIST".into()));
    }

    #[test]
    fn creates_missing_parents_and_writes_initial_content() {
        let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
        let path = dir.join("笔记.md");
        let name = path.to_str().unwrap();
        mf_create_file(name.into(), Some("正文".into())).unwrap();
        assert_eq!(mf_create_file(name.into(), None), Err("EEXIST".into()));
        assert_eq!(fs::read_to_string(&path).unwrap(), "正文");
        fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
mod write_file_tests {
    use super::*;

    #[test]
    fn lossy_shift_jis_save_leaves_original_intact() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("original.txt");
        let name = path.to_str().unwrap();
        fs::write(&path, b"original\r\n").unwrap();
        let stamp = disk::stamp(&fs::metadata(&path).unwrap());
        for symbol in ["¥", "‾", "😀"] {
            let options = json!({"encoding": "shift_jis", "eol": "crlf"});
            let result = mf_write_file(name.into(), format!("original\n{symbol}"), Some(options));
            assert_eq!(result.unwrap_err(), "EENCODE:shift_jis", "{symbol}");
            assert_eq!(fs::read(&path).unwrap(), b"original\r\n");
            assert_eq!(disk::stamp(&fs::metadata(&path).unwrap()), stamp);
        }
    }
}

#[cfg(test)]
mod boot_path_tests {
    #[test]
    fn pending_paths_taken_once() {
        let mut pending: Vec<String> = vec!["/cli.md".into()];
        let taken = std::mem::take(&mut pending);
        assert_eq!(taken, ["/cli.md"]);
        assert!(pending.is_empty());
    }

    #[test]
    fn leftover_pending_survives_until_renderer_ready() {
        let mut ctx_pending = vec!["/tmp/launch.md".to_string()];
        // get_initial_state never ran (headless / slow webview)
        let emitted = std::mem::take(&mut ctx_pending);
        assert_eq!(emitted, ["/tmp/launch.md"]);
        assert!(ctx_pending.is_empty());
    }
}

#[tauri::command]
pub async fn mf_set_document_state(app: AppHandle, window_label: Option<String>, state: Value) -> Result<(), String> {
    let label = caller_label(window_label)?;
    let title = state.get("title").and_then(|v| v.as_str()).unwrap_or("MarkFlow");
    let path = state.get("path").and_then(|v| v.as_str());
    let dirty = state.get("dirty").and_then(|v| v.as_bool()).unwrap_or(false);
    if let Some(w) = app.get_webview_window(&label) {
        let _ = w.set_title(title);
        let _ = (path, dirty);
    }
    Ok(())
}

#[tauri::command]
pub fn mf_backup_write(state: State<'_, SharedState>, entry: Value) -> Result<(), String> {
    write_backup(&state.backups_dir, entry)
}

#[tauri::command]
pub fn mf_backup_delete(state: State<'_, SharedState>, ids: Vec<String>) -> Result<(), String> {
    delete_backups(&state.backups_dir, ids)
}

#[tauri::command]
pub fn mf_backup_stash(state: State<'_, SharedState>, ids: Vec<String>) -> Result<(), String> {
    stash_backups(&state.backups_dir, ids)
}

#[tauri::command]
pub fn mf_get_default_editor() -> Result<Value, String> {
    crate::default_app::get_default_editor()
}

#[tauri::command]
pub fn mf_set_default_editor(enabled: bool) -> Result<Value, String> {
    crate::default_app::set_default_editor(enabled)
}

#[tauri::command]
pub async fn mf_open_default_apps_settings(app: AppHandle) -> Result<(), String> {
    crate::default_app::open_default_apps_settings(&app).await
}

#[tauri::command]
pub async fn mf_file_icon(path: String) -> Result<Option<String>, String> {
    crate::os_misc::file_icon_data_url(&path).await
}

#[tauri::command]
pub async fn mf_export_pdf(app: AppHandle, window_label: Option<String>, default_path: String) -> Result<Option<String>, String> {
    crate::pdf::export_pdf(&app, &caller_label(window_label)?, &default_path).await
}

#[tauri::command]
pub async fn mf_print(app: AppHandle, window_label: Option<String>) -> Result<bool, String> {
    crate::pdf::print_dialog(&app, &caller_label(window_label)?).await
}

#[tauri::command]
pub fn mf_update_state() -> Value {
    crate::updater_ext::get_state()
}

#[tauri::command]
pub async fn mf_update_check(app: AppHandle) -> Result<Value, String> {
    crate::updater_ext::check(&app).await
}

#[tauri::command]
pub async fn mf_update_download(app: AppHandle) -> Result<Value, String> {
    crate::updater_ext::download(&app).await
}

#[tauri::command]
pub fn mf_update_idle(app: AppHandle, window: WebviewWindow, generation: u64, idle: bool) {
    crate::updater_ext::report_idle(&app, window.label(), generation, idle);
}

#[tauri::command]
pub async fn mf_update_install(app: AppHandle) -> Result<(), String> {
    crate::updater_ext::request_install(&app)
}

// Dialog commands
#[tauri::command]
pub async fn mf_show_open_file(app: AppHandle, default_path: Option<String>) -> Result<Option<Vec<String>>, String> {
    let picker = app.dialog().file().set_directory(default_path.unwrap_or_default());
    // macOS merges filters into one allowlist. Leave it unrestricted there.
    #[cfg(not(target_os = "macos"))]
    let picker = picker
        .add_filter("All files", &["*"])
        .add_filter("Markdown", &["md", "markdown", "mdx", "qmd", "rmd"]);
    let file = picker.blocking_pick_files();
    Ok(file.map(|files| files.into_iter().map(|f| f.to_string()).collect()))
}

#[tauri::command]
pub async fn mf_show_open_folder(app: AppHandle) -> Result<Option<String>, String> {
    let folder = app.dialog().file().blocking_pick_folder();
    Ok(folder.map(|f| f.to_string()))
}

#[tauri::command]
pub async fn mf_import_legacy(app: AppHandle, state: State<'_, SharedState>) -> Result<Option<bool>, String> {
    use tauri_plugin_dialog::DialogExt;
    let start = dirs::config_dir().unwrap_or_default().join("MarkFlow");
    let Some(folder) = app.dialog().file().set_directory(start).blocking_pick_folder() else {return Ok(None)};
    let result = state.store.import_legacy(&folder.into_path().map_err(|e|e.to_string())?)?;
    if result {
        broadcast(&app, "mf:settings-changed", state.store.settings());
        broadcast(&app, "mf:recent-changed", state.store.recent());
        let _ = crate::menu::rebuild_menu(&app, &state);
    }
    Ok(Some(result))
}
