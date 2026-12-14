#[cfg(windows)]
mod windows_theme;

use crate::app_state::SharedState;
use crate::locale::{cmd_def, cmd_label, key_of, to_accelerator, tr};
use crate::windows;
use std::path::Path;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::{AppHandle, Manager, Runtime};
use tauri_plugin_opener::OpenerExt;

fn focused_label(state: &SharedState) -> Option<String> {
    if let Some(l) = state.last_focused.lock().clone() {
        return Some(l);
    }
    state.windows.lock().keys().next().cloned()
}

fn make_cmd<R: Runtime>(app: &AppHandle<R>, id: &str, locale: &str, mac: bool) -> Result<MenuItem<R>, String> {
    let label = cmd_label(locale, id, mac);
    let native = cmd_def(id).and_then(|d| d.native).unwrap_or(false);
    let accel = if native {
        None
    } else {
        to_accelerator(key_of(id, mac))
    };
    MenuItem::with_id(app, id, label, true, accel.as_deref()).map_err(|e| e.to_string())
}

fn sep<R: Runtime>(app: &AppHandle<R>, sub: &Submenu<R>) -> Result<(), String> {
    sub.append(&PredefinedMenuItem::separator(app).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())
}

fn append_cmd<R: Runtime>(
    app: &AppHandle<R>,
    sub: &Submenu<R>,
    id: &str,
    locale: &str,
    mac: bool,
) -> Result<(), String> {
    sub.append(&make_cmd(app, id, locale, mac)?)
        .map_err(|e| e.to_string())
}

fn recent_items<R: Runtime>(
    app: &AppHandle<R>,
    state: &SharedState,
    locale: &str,
) -> Result<Vec<MenuItem<R>>, String> {
    let mut items = Vec::new();
    let recent = state.store.recent();
    let slice: Vec<_> = recent.into_iter().take(15).collect();
    if slice.is_empty() {
        items.push(
            MenuItem::with_id(app, "recent-empty", tr(locale, "menu.noRecent", None), false, None::<&str>)
                .map_err(|e| e.to_string())?,
        );
    } else {
        for (i, r) in slice.iter().enumerate() {
            let name = Path::new(&r.path)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(&r.path);
            let prefix = if r.kind == "folder" { "📁 " } else { "" };
            let label = format!("{prefix}{name}  —  {}", r.path);
            items.push(
                MenuItem::with_id(app, format!("recent-{i}"), label, true, None::<&str>)
                    .map_err(|e| e.to_string())?,
            );
        }
    }
    items.push(
        MenuItem::with_id(app, "clear-recent", tr(locale, "menu.clearRecent", None), true, None::<&str>)
            .map_err(|e| e.to_string())?,
    );
    Ok(items)
}

pub fn rebuild_menu(app: &AppHandle, state: &SharedState) -> Result<(), String> {
    let settings = state.store.settings();
    let locale = crate::locale::resolve_locale(&settings);
    let mac = cfg!(target_os = "macos");
    let theme = settings.theme.clone();
    let mut subs: Vec<Submenu<tauri::Wry>> = Vec::new();

    #[cfg(target_os = "macos")]
    {
        let app_menu = Submenu::with_id(app, "app", "MarkFlow", true).map_err(|e| e.to_string())?;
        append_cmd(app, &app_menu, "about", locale, true)?;
        append_cmd(app, &app_menu, "check-updates", locale, true)?;
        sep(app, &app_menu)?;
        append_cmd(app, &app_menu, "settings", locale, true)?;
        sep(app, &app_menu)?;
        app_menu
            .append(
                &PredefinedMenuItem::services(app, Some(&tr(locale, "menu.services", None)))
                    .map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())?;
        sep(app, &app_menu)?;
        app_menu
            .append(&PredefinedMenuItem::hide(app, Some(&tr(locale, "menu.hide", None))).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        app_menu
            .append(
                &PredefinedMenuItem::hide_others(app, Some(&tr(locale, "menu.hideOthers", None)))
                    .map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())?;
        app_menu
            .append(&PredefinedMenuItem::show_all(app, Some(&tr(locale, "menu.unhide", None))).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        sep(app, &app_menu)?;
        app_menu
            .append(
                &MenuItem::with_id(app, "quit", tr(locale, "menu.quit", None), true, Some("Cmd+Q"))
                    .map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())?;
        subs.push(app_menu);
    }

    // File
    let file = Submenu::with_id(app, "file", tr(locale, "menu.file", None), true).map_err(|e| e.to_string())?;
    append_cmd(app, &file, "new-file", locale, mac)?;
    append_cmd(app, &file, "new-window", locale, mac)?;
    sep(app, &file)?;
    append_cmd(app, &file, "open-file", locale, mac)?;
    append_cmd(app, &file, "open-folder", locale, mac)?;
    let recent_sub = Submenu::with_id(app, "open-recent", tr(locale, "menu.openRecent", None), true)
        .map_err(|e| e.to_string())?;
  let recents = recent_items(app, state, locale)?;
    for r in recents.iter() {
        recent_sub.append(r).map_err(|e| e.to_string())?;
    }
    file.append(&recent_sub).map_err(|e| e.to_string())?;
    append_cmd(app, &file, "close-folder", locale, mac)?;
    sep(app, &file)?;
    for id in ["save", "save-as", "save-all"] {
        append_cmd(app, &file, id, locale, mac)?;
    }
    sep(app, &file)?;
    for id in ["export-html", "export-pdf", "print"] {
        append_cmd(app, &file, id, locale, mac)?;
    }
    sep(app, &file)?;
    append_cmd(app, &file, "close-tab", locale, mac)?;
    append_cmd(app, &file, "reopen-closed-tab", locale, mac)?;
    append_cmd(app, &file, "close-window", locale, mac)?;
    #[cfg(not(target_os = "macos"))]
    {
        sep(app, &file)?;
        append_cmd(app, &file, "settings", locale, mac)?;
        sep(app, &file)?;
        file.append(
            &MenuItem::with_id(app, "quit", tr(locale, "menu.exit", None), true, None::<&str>)
                .map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
    }
    subs.push(file);

    // Edit
    let edit = Submenu::with_id(app, "edit", tr(locale, "menu.edit", None), true).map_err(|e| e.to_string())?;
    for id in ["undo", "redo", "soft-undo"] {
        append_cmd(app, &edit, id, locale, mac)?;
    }
    sep(app, &edit)?;
    edit.append(
        &PredefinedMenuItem::cut(app, Some(&tr(locale, "menu.cut", None))).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    edit.append(
        &PredefinedMenuItem::copy(app, Some(&tr(locale, "menu.copy", None))).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    edit.append(
        &PredefinedMenuItem::paste(app, Some(&tr(locale, "menu.paste", None))).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    append_cmd(app, &edit, "paste-indent", locale, mac)?;
    append_cmd(app, &edit, "select-all", locale, mac)?;
    sep(app, &edit)?;
    let line = Submenu::with_id(app, "group-line", tr(locale, "cmd.groupLine", None), true).map_err(|e| e.to_string())?;
    for id in ["indent", "outdent"] {
        append_cmd(app, &line, id, locale, mac)?;
    }
    sep(app, &line)?;
    for id in ["swap-line-up", "swap-line-down", "duplicate-line", "delete-line", "join-lines"] {
        append_cmd(app, &line, id, locale, mac)?;
    }
    edit.append(&line).map_err(|e| e.to_string())?;
    let textm = Submenu::with_id(app, "group-text", tr(locale, "cmd.groupText", None), true).map_err(|e| e.to_string())?;
    for id in [
        "insert-line-after",
        "insert-line-before",
        "delete-to-eol",
        "delete-to-bol",
        "toggle-comment",
        "toggle-block-comment",
        "upper-case",
        "lower-case",
    ] {
        if matches!(id, "delete-to-eol" | "toggle-comment") {
            sep(app, &textm)?;
        }
        append_cmd(app, &textm, id, locale, mac)?;
    }
    edit.append(&textm).map_err(|e| e.to_string())?;
    let fold = Submenu::with_id(app, "group-fold", tr(locale, "cmd.groupFold", None), true).map_err(|e| e.to_string())?;
    for id in ["fold", "unfold", "fold-all", "unfold-all"] {
        append_cmd(app, &fold, id, locale, mac)?;
    }
    sep(app, &fold)?;
    for n in 1..=6 {
        append_cmd(app, &fold, &format!("fold-level-{n}"), locale, mac)?;
    }
    edit.append(&fold).map_err(|e| e.to_string())?;
    sep(app, &edit)?;
    append_cmd(app, &edit, "sort-lines", locale, mac)?;
    append_cmd(app, &edit, "sort-lines-case", locale, mac)?;
    subs.push(edit);

    // Selection
    let sel = Submenu::with_id(app, "selection", tr(locale, "menu.selection", None), true).map_err(|e| e.to_string())?;
    for id in [
        "split-into-lines",
        "add-cursor-above",
        "add-cursor-below",
        "select-line",
        "expand-brackets",
        "expand-indentation",
        "expand-scope",
    ] {
        if id == "select-line" {
            sep(app, &sel)?;
        }
        append_cmd(app, &sel, id, locale, mac)?;
    }
    subs.push(sel);

    // Find
    let findm = Submenu::with_id(app, "find", tr(locale, "menu.findMenu", None), true).map_err(|e| e.to_string())?;
    for id in [
        "find",
        "find-next",
        "find-prev",
        "replace",
        "quick-find-next",
        "select-all-occurrences",
        "select-next-occurrence",
        "skip-occurrence",
        "use-selection-find",
        "find-toggle-regex",
        "find-toggle-case",
        "find-toggle-word",
        "search-in-folder",
    ] {
        if matches!(id, "quick-find-next" | "use-selection-find" | "find-toggle-regex") {
            sep(app, &findm)?;
        }
        append_cmd(app, &findm, id, locale, mac)?;
    }
    subs.push(findm);

    // View
    let view = Submenu::with_id(app, "view", tr(locale, "menu.view", None), true).map_err(|e| e.to_string())?;
    for id in ["toggle-sidebar", "show-files", "show-outline", "view-preview", "view-edit", "view-split", "toggle-view", "toggle-minimap"] {
        if id == "view-preview" {
            sep(app, &view)?;
        }
        append_cmd(app, &view, id, locale, mac)?;
    }
    sep(app, &view)?;
    let themes = Submenu::with_id(app, "theme", tr(locale, "menu.theme", None), true).map_err(|e| e.to_string())?;
    for (id, key, value) in [
        ("theme-system", "menu.themeSystem", "system"),
        ("theme-light", "menu.themeLight", "light"),
        ("theme-dark", "menu.themeDark", "dark"),
    ] {
        themes
            .append(
                &CheckMenuItem::with_id(
                    app,
                    id,
                    tr(locale, key, None),
                    true,
                    theme == value,
                    None::<&str>,
                )
                .map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())?;
    }
    view.append(&themes).map_err(|e| e.to_string())?;
    sep(app, &view)?;
    view.append(&PredefinedMenuItem::zoom_in(app, Some(&tr(locale, "menu.zoomIn", None))).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    view.append(
        &PredefinedMenuItem::zoom_out(app, Some(&tr(locale, "menu.zoomOut", None))).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    sep(app, &view)?;
    view.append(
        &PredefinedMenuItem::fullscreen(app, Some(&tr(locale, "menu.fullscreen", None))).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    append_cmd(app, &view, "focus-mode", locale, mac)?;
    sep(app, &view)?;
    view.append(
        &MenuItem::with_id(app, "toggle-devtools", tr(locale, "menu.devtools", None), true, None::<&str>)
            .map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    subs.push(view);

    // Goto
    let goto = Submenu::with_id(app, "goto", tr(locale, "menu.goto", None), true).map_err(|e| e.to_string())?;
    for id in ["quick-open", "command-palette", "goto-heading", "goto-heading-project", "goto-line", "jump-back", "jump-forward", "jump-bracket"] {
        if matches!(id, "goto-heading" | "jump-back") {
            sep(app, &goto)?;
        }
        append_cmd(app, &goto, id, locale, mac)?;
    }
    let tabs = Submenu::with_id(app, "group-tabs", tr(locale, "cmd.groupTabs", None), true).map_err(|e| e.to_string())?;
    append_cmd(app, &tabs, "next-tab", locale, mac)?;
    append_cmd(app, &tabs, "prev-tab", locale, mac)?;
    sep(app, &tabs)?;
    for n in 1..=9 {
        append_cmd(app, &tabs, &format!("tab-{n}"), locale, mac)?;
    }
    goto.append(&tabs).map_err(|e| e.to_string())?;
    let bookmarks = Submenu::with_id(app, "group-bookmarks", tr(locale, "cmd.groupBookmarks", None), true)
        .map_err(|e| e.to_string())?;
    for id in ["bookmark-toggle", "bookmark-next", "bookmark-prev", "bookmark-clear"] {
        append_cmd(app, &bookmarks, id, locale, mac)?;
    }
    goto.append(&bookmarks).map_err(|e| e.to_string())?;
    subs.push(goto);

    // Format
    let fmt = Submenu::with_id(app, "format", tr(locale, "menu.format", None), true).map_err(|e| e.to_string())?;
    for id in [
        "format-bold", "format-italic", "format-strike", "format-code", "format-link", "format-image",
    ] {
        append_cmd(app, &fmt, id, locale, mac)?;
    }
    sep(app, &fmt)?;
    for n in 1..=6 {
        append_cmd(app, &fmt, &format!("format-h{n}"), locale, mac)?;
    }
    sep(app, &fmt)?;
    for id in ["format-quote", "format-ul", "format-ol", "format-task"] {
        append_cmd(app, &fmt, id, locale, mac)?;
    }
    sep(app, &fmt)?;
    for id in ["format-codeblock", "format-table", "format-math", "format-hr"] {
        append_cmd(app, &fmt, id, locale, mac)?;
    }
    subs.push(fmt);

    // Window
    let win_menu = Submenu::with_id(app, "window", tr(locale, "menu.window", None), true).map_err(|e| e.to_string())?;
    win_menu
        .append(&PredefinedMenuItem::minimize(app, Some(&tr(locale, "menu.minimize", None))).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    win_menu
        .append(&PredefinedMenuItem::maximize(app, Some(&tr(locale, "menu.zoom", None))).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    #[cfg(target_os = "macos")]
    {
        sep(app, &win_menu)?;
        win_menu
            .append(
                &PredefinedMenuItem::bring_all_to_front(app, Some(&tr(locale, "menu.front", None)))
                    .map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())?;
    }
    subs.push(win_menu);

    // Help
    let help = Submenu::with_id(app, "help", tr(locale, "menu.help", None), true).map_err(|e| e.to_string())?;
    append_cmd(app, &help, "markdown-guide", locale, mac)?;
    sep(app, &help)?;
    help.append(
        &MenuItem::with_id(app, "help-commonmark", "CommonMark Spec", true, None::<&str>).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    help.append(
        &MenuItem::with_id(app, "help-gfm", "GitHub Flavored Markdown", true, None::<&str>).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    #[cfg(not(target_os = "macos"))]
    {
        sep(app, &help)?;
        append_cmd(app, &help, "check-updates", locale, mac)?;
        append_cmd(app, &help, "about", locale, mac)?;
    }
    subs.push(help);

    let top: Vec<&dyn tauri::menu::IsMenuItem<tauri::Wry>> = subs.iter().map(|s| s as _).collect();
    let menu = Menu::with_items(app, &top).map_err(|e| e.to_string())?;
    app.set_menu(menu).map_err(|e| e.to_string())?;
    // Replacing the native menu also replaces its per-window theme state.
    #[cfg(windows)]
    windows_theme::sync(app, &theme)?;
    Ok(())
}

pub fn on_menu_event(app: &AppHandle, state: &SharedState, id: &str) {
    if id.starts_with("recent-") && id != "recent-empty" {
        if let Ok(idx) = id.strip_prefix("recent-").unwrap_or("").parse::<usize>() {
            let recent = state.store.recent();
            if let Some(item) = recent.get(idx) {
                let st = state.clone();
                let paths = vec![item.path.clone()];
                let app2 = app.clone();
                tauri::async_runtime::spawn(async move {
                    let _ = windows::open_paths(&app2, &st, paths, None);
                });
            }
        }
        return;
    }
    match id {
        "quit" => return windows::request_quit(app, state),
        "help-commonmark" => {
            let _ = app.opener().open_url("https://spec.commonmark.org/", None::<&str>);
            return;
        }
        "help-gfm" => {
            let _ = app.opener().open_url("https://github.github.com/gfm/", None::<&str>);
            return;
        }
        "toggle-devtools" => {
            if let Some(label) = focused_label(state) {
                if let Some(w) = app.get_webview_window(&label) {
                    w.open_devtools();
                }
            }
            return;
        }
        "new-window" => {
            let st = state.clone();
            let app2 = app.clone();
            tauri::async_runtime::spawn(async move {
                let _ = windows::create_window(&app2, &st, vec![], false).await;
            });
            return;
        }
        _ => {}
    }
    windows::dispatch_menu_command(app, state, id);
}
