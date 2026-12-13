#![cfg(target_os = "macos")]

use block2::RcBlock;
use objc2::MainThreadMarker;
use objc2_foundation::{NSData, NSError};
use objc2_web_kit::{WKPDFConfiguration, WKWebView};
use std::path::Path;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::WebviewWindow;

const PREPARE_EXPORT_JS: &str = r#"
(function () {
  document.documentElement.classList.add('mf-print-export');
  if (!document.getElementById('mf-pdf-page')) {
    const s = document.createElement('style');
    s.id = 'mf-pdf-page';
    s.textContent = '@page { size: A4; margin: 0.6in; } html { -webkit-print-color-adjust: exact; print-color-adjust: exact; }';
    document.head.appendChild(s);
  }
  return true;
})();
"#;

const CLEANUP_EXPORT_JS: &str = "document.documentElement.classList.remove('mf-print-export');";

pub async fn prepare_print_export(win: &WebviewWindow) -> Result<(), String> {
    win.eval(PREPARE_EXPORT_JS).map_err(|e| e.to_string())?;
    tokio::time::sleep(Duration::from_millis(150)).await;
    Ok(())
}

pub fn cleanup_print_export(win: &WebviewWindow) {
    let _ = win.eval(CLEANUP_EXPORT_JS);
}

pub async fn write_webview_pdf(win: &WebviewWindow, dest: &Path) -> Result<(), String> {
    prepare_print_export(win).await?;
    let dest = dest.to_path_buf();
    let slot = Arc::new(Mutex::new(None));
    let slot2 = slot.clone();
    win.with_webview(move |platform| {
        *slot2.lock().unwrap() = Some(create_pdf_bytes(platform.inner()));
    })
    .map_err(|e| e.to_string())?;
    let bytes = slot.lock().unwrap().take().ok_or("PDF export failed")??;
    cleanup_print_export(win);
    std::fs::write(&dest, bytes).map_err(|e| e.to_string())
}

fn create_pdf_bytes(webview_ptr: *mut std::ffi::c_void) -> Result<Vec<u8>, String> {
    MainThreadMarker::new().ok_or("PDF export must run on the main thread")?;
    unsafe { create_pdf_bytes_inner(webview_ptr) }
}

unsafe fn create_pdf_bytes_inner(webview_ptr: *mut std::ffi::c_void) -> Result<Vec<u8>, String> {
    let wk: &WKWebView = &*(webview_ptr as *const WKWebView);
    let mtm = MainThreadMarker::new().ok_or("main thread")?;
    let config = WKPDFConfiguration::new(mtm);
    config.setAllowTransparentBackground(false);

    let (tx, rx) = mpsc::sync_channel::<Result<Vec<u8>, String>>(1);
    let block = RcBlock::new(move |data: *mut NSData, error: *mut NSError| {
        if !data.is_null() {
            let bytes = unsafe { &*data }.to_vec();
            let _ = tx.send(Ok(bytes));
        } else if !error.is_null() {
            let _ = tx.send(Err("WKWebView PDF export failed".into()));
        } else {
            let _ = tx.send(Err("WKWebView PDF export returned no data".into()));
        }
    });
    unsafe {
        wk.createPDFWithConfiguration_completionHandler(Some(&config), &block);
    }

    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        match rx.try_recv() {
            Ok(v) => return v,
            Err(mpsc::TryRecvError::Disconnected) => return Err("PDF handler dropped".into()),
            Err(mpsc::TryRecvError::Empty) => {
                if Instant::now() >= deadline {
                    return Err("PDF export timed out".into());
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
}