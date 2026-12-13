use tauri::{AppHandle, Manager, WebviewWindow};

#[cfg(target_os = "macos")]
use crate::pdf_mac;

pub async fn export_pdf(app: &AppHandle, label: &str, default_path: &str) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::DialogExt;
    let picked = app
        .dialog()
        .file()
        .set_file_name(default_path)
        .add_filter("PDF", &["pdf"])
        .blocking_save_file();
    let Some(dest) = picked else { return Ok(None) };
    let dest = dest.to_string();
    let win = app.get_webview_window(label).ok_or("No window")?;
    #[cfg(target_os = "macos")]
    {
        pdf_mac::write_webview_pdf(&win, std::path::Path::new(&dest)).await?;
        return Ok(Some(dest));
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = win;
        Err("PDF export is only wired on macOS in this dev build".into())
    }
}

pub async fn print_dialog(app: &AppHandle, label: &str) -> Result<bool, String> {
    let Some(win) = app.get_webview_window(label) else {
        return Ok(false);
    };
    #[cfg(target_os = "macos")]
    {
        pdf_mac::prepare_print_export(&win).await?;
        let res = win.eval("window.print(); true").map(|_| true);
        pdf_mac::cleanup_print_export(&win);
        return res.map_err(|e| e.to_string());
    }
    #[cfg(not(target_os = "macos"))]
    {
        win.eval("window.print()").map_err(|e| e.to_string())?;
        Ok(true)
    }
}

#[tauri::command]
pub async fn mf_internal_save_pdf(
    _app: AppHandle,
    _window_label: Option<String>,
    _path: String,
) -> Result<(), String> {
    Ok(())
}