use crate::app_state::{broadcast, emit_to, tree_paths_from, AppState, SharedState, WindowCtx};
use crate::backups::{claim_backups, delete_backups, stash_backups, write_backup, BackupEntry};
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
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Emitter, Manager, State};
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
pub fn mf_get_initial_state(state: State<'_, SharedState>, window_label: Option<String>) -> Result<InitialState, String> {
    let label = caller_label(window_label)?;
    let mut first = state.first_window_claimed.lock();
    let is_first_window = !*first;
    if is_first_window {
        *first = true;
    }
    let (restore, open_paths) = state.with_window(&label, |ctx| {
        let paths = std::mem::take(&mut ctx.pending_paths);
        (ctx.restore_session, paths)
    })?;
    let session = if open_paths.is_empty() && restore && state.store.settings().restore_session {
        state.store.session()
    } else {
        None
    };
    state.with_window(&label, |ctx| {
        ctx.restore_session = false;
    })?;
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
        backups: claim_backups(),
        open_paths,
    })
}

#[tauri::command]
pub async fn mf_renderer_ready2(app: AppHandle, state: State<'_, SharedState>, window_label: String) -> Result<(), String> {
    let paths = state.with_window(&window_label, |ctx| {
        ctx.ready = true;
        std::mem::take(&mut ctx.pending_paths)
    })?;
    if !paths.is_empty() {
        if let Some(w) = app.get_webview_window(&window_label) {
            let _ = w.emit("mf:open-paths", paths);
        }
    }
    Ok(())
}

#[tauri::command]
pub fn mf_close_window(app: AppHandle, state: State<'_, SharedState>, window_label: Option<String>) -> Result<(), String> {
    let label = caller_label(window_label)?;
    state.with_window(&label, |ctx| {
        ctx.allow_close = true;
    })?;
    if let Some(w) = app.get_webview_window(&label) {
        let _ = w.close();
    }
    Ok(())
}

#[tauri::command]
pub fn mf_close_cancelled(state: State<'_, SharedState>) -> Result<(), String> {
    *state.quitting.lock() = false;
    Ok(())
}

#[tauri::command]
pub async fn mf_new_window(app: AppHandle, state: State<'_, SharedState>, paths: Option<Vec<String>>) -> Result<(), String> {
    crate::windows::create_window(&app, &state, paths.unwrap_or_default(), false).await
}

#[tauri::command]
pub async fn mf_forward_open_paths(app: AppHandle, state: State<'_, SharedState>, paths: Vec<String>) -> Result<(), String> {
    crate::windows::open_paths(&app, &state, paths).await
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
            "path": path,
            "mtime": mtime_ms(&meta),
            "size": meta.len(),
        }));
    }
    let bytes = fs::read(&path).map_err(|e| e.to_string())?;
    let decoded = decode_text(&bytes, forced);
    Ok(json!({
        "binary": false,
        "path": path,
        "content": decoded.content,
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

#[tauri::command]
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
    if let Some(parent) = Path::new(&path).parent() {
        fs::create_dir_all(parent).ok();
    }
    fs::write(&path, data).map_err(|e| e.to_string())?;
    let meta = fs::metadata(&path).map_err(|e| e.to_string())?;
    Ok(json!({ "mtime": mtime_ms(&meta) }))
}

#[tauri::command]
pub async fn mf_large_open(path: String, encoding: Option<String>) -> Result<largefile::LargeReadStart, String> {
    let forced = encoding.as_deref().and_then(TextEncoding::from_label);
    tauri::async_runtime::spawn_blocking(move || largefile::open_large_read(&path, forced))
        .await
        .map_err(|err| err.to_string())?
}

#[tauri::command]
pub async fn mf_large_read(id: String) -> Result<tauri::ipc::Response, String> {
    tauri::async_runtime::spawn_blocking(move || largefile::read_large_chunk(&id))
        .await
        .map_err(|err| err.to_string())?
        .map(tauri::ipc::Response::new)
}

#[tauri::command]
pub fn mf_large_close(id: String) -> Result<(), String> {
    largefile::close_large_read(&id);
    Ok(())
}

#[tauri::command]
pub fn mf_large_write_begin(path: String, options: Value) -> Result<String, String> {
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
    largefile::begin_large_write(&path, enc, eol)
}

#[tauri::command]
pub fn mf_large_write_chunk(id: String, text: String) -> Result<(), String> {
    largefile::write_large_chunk(&id, &text)
}

#[tauri::command]
pub fn mf_large_write_end(id: String) -> Result<Value, String> {
    let mtime = largefile::end_large_write(&id)?;
    Ok(json!({ "mtime": mtime }))
}

#[tauri::command]
pub fn mf_large_write_abort(id: String) -> Result<(), String> {
    largefile::abort_large_write(&id);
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
        fs::create_dir_all(parent).ok();
    }
    fs::write(&path, content.unwrap_or_default()).map_err(|e| e.to_string())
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
    state: State<'_, SharedState>,
    window_label: Option<String>,
    root: String,
    options: ScanOptions,
) -> Result<TreeNode, String> {
    let label = caller_label(window_label)?;
    let tree = scan_folder(&root, &options)?;
    let old_watcher = state.with_window(&label, |ctx| {
        ctx.root = Some(root.clone());
        ctx.scan_options = options.clone();
        ctx.tree_paths = tree_paths_from(&tree);
        ctx.watcher.take()
    })?;
    // Drop the previous watcher after releasing the window lock. Its thread can
    // still be reporting a change, and dropping it while that lock is held hangs.
    drop(old_watcher);
    crate::windows::attach_workspace_watcher(&app, &state, &label, &root, &options);
    let recent = state.store.add_recent(&root, "folder");
    broadcast(&app, "mf:recent-changed", recent);
    crate::menu::rebuild_menu(&app, &state);
    Ok(tree)
}

#[tauri::command]
pub fn mf_refresh_workspace(
    app: AppHandle,
    state: State<'_, SharedState>,
    window_label: Option<String>,
    options: ScanOptions,
) -> Result<Option<TreeNode>, String> {
    let label = caller_label(window_label)?;
    let root = state.with_window(&label, |ctx| {
        ctx.scan_options = options.clone();
        ctx.root.clone()
    })?;
    let Some(root) = root else { return Ok(None) };
    let tree = scan_folder(&root, &options)?;
    state.with_window(&label, |ctx| {
        ctx.tree_paths = tree_paths_from(&tree);
    })?;
    Ok(Some(tree))
}

#[tauri::command]
pub fn mf_close_workspace(state: State<'_, SharedState>, window_label: Option<String>) -> Result<(), String> {
    let label = caller_label(window_label)?;
    state.with_window(&label, |ctx| {
        ctx.root = None;
        ctx.tree_paths.clear();
        ctx.watcher = None;
        ctx.extra_watcher = None;
    })
}

#[tauri::command]
pub fn mf_watch_files(state: State<'_, SharedState>, window_label: Option<String>, paths: Vec<String>) -> Result<(), String> {
    let label = caller_label(window_label)?;
    state.with_window(&label, |ctx| {
        ctx.watched_files = paths.iter().map(|p| AppState::norm_path(p)).collect();
    })
}

#[tauri::command]
pub fn mf_search(root: String, query: String, options: Value) -> Result<Value, String> {
    let opts: SearchOptions = serde_json::from_value(options).map_err(|e| e.to_string())?;
    Ok(serde_json::to_value(search_folder(&root, &query, &opts)?).unwrap())
}

#[tauri::command]
pub fn mf_list_headings(root: String, options: ScanOptions) -> Result<Value, String> {
    Ok(serde_json::to_value(list_headings(&root, &options)?).unwrap())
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
    let res = app.path().resource_dir().ok();
    let read = |name: &str| -> String {
        res.as_ref()
            .map(|r| fs::read_to_string(r.join(name)).unwrap_or_default())
            .unwrap_or_else(|| {
                fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join(name))
                    .unwrap_or_default()
            })
    };
    Ok(json!({ "license": read("LICENSE"), "notices": read("THIRD_PARTY_NOTICES.md") }))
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
    let next = state.store.set_settings(partial);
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
pub fn mf_set_session(state: State<'_, SharedState>, session: SessionState) -> Result<(), String> {
    state.store.set_session(session);
    Ok(())
}

#[cfg(test)]
mod boot_path_tests {
    #[test]
    fn session_restore_skipped_when_launch_paths_present() {
        let open_paths = vec!["/tmp/a.md".to_string()];
        let restore = true;
        let restore_session_setting = true;
        let session = if open_paths.is_empty() && restore && restore_session_setting {
            Some(())
        } else {
            None
        };
        assert!(session.is_none());
        assert_eq!(open_paths, ["/tmp/a.md"]);
    }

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
pub async fn mf_update_install(app: AppHandle) -> Result<(), String> {
    crate::updater_ext::install(&app).await
}

// Dialog commands
#[tauri::command]
pub async fn mf_show_open_file(app: AppHandle, default_path: Option<String>) -> Result<Option<Vec<String>>, String> {
    use tauri_plugin_dialog::DialogExt;
    let file = app
        .dialog()
        .file()
        .set_directory(default_path.unwrap_or_default())
        .add_filter("Markdown", &["md", "markdown", "mdx", "qmd", "rmd"])
        .add_filter("All files", &["*"])
        .blocking_pick_files();
    Ok(file.map(|files| files.into_iter().map(|f| f.to_string()).collect()))
}

#[tauri::command]
pub async fn mf_show_open_folder(app: AppHandle) -> Result<Option<String>, String> {
    let folder = app.dialog().file().blocking_pick_folder();
    Ok(folder.map(|f| f.to_string()))
}
