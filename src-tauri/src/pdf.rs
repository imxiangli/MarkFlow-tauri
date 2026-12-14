use tauri::{AppHandle, Manager};

#[cfg(target_os = "macos")]
use crate::pdf_mac;

#[cfg(not(target_os = "macos"))]
pub async fn export_pdf(_: &AppHandle, _: &str, _: &str) -> Result<Option<String>, String> {
    Err("PDF export is unavailable on this platform. Use Print to save as PDF.".into())
}

#[cfg(target_os = "macos")]
pub async fn export_pdf(
    app: &AppHandle,
    label: &str,
    default_path: &str,
) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::DialogExt;
    let path = std::path::Path::new(default_path);
    let picked = app
        .dialog()
        .file()
        .set_directory(path.parent().unwrap_or_else(|| std::path::Path::new(".")))
        .set_file_name(path.file_name().unwrap_or_default().to_string_lossy())
        .add_filter("PDF", &["pdf"])
        .blocking_save_file();
    let Some(dest) = picked else { return Ok(None) };
    let dest = dest.into_path().map_err(|e| e.to_string())?;
    let win = app.get_webview_window(label).ok_or("No window")?;
    pdf_mac::write_webview_pdf(&win, &dest).await?;
    Ok(Some(dest.to_string_lossy().into_owned()))
}

pub async fn print_dialog(app: &AppHandle, label: &str) -> Result<bool, String> {
    let Some(win) = app.get_webview_window(label) else {
        return Ok(false);
    };
    #[cfg(target_os = "macos")]
    {
        pdf_mac::prepare_print_export(&win).await?;
        let res = win.print().map(|_| true);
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
