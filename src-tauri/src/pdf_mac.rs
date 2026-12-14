use block2::RcBlock;
use objc2::{class, msg_send, rc::Retained, runtime::AnyObject, MainThreadMarker};
use objc2_foundation::{NSData, NSError, NSPoint, NSRect, NSSize, NSString};
use objc2_web_kit::{WKPDFConfiguration, WKWebView};
use std::{path::Path, sync::Mutex, time::Duration};
use tauri::WebviewWindow;

#[link(name = "PDFKit", kind = "framework")]
extern "C" {}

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

const CLEANUP_EXPORT_JS: &str = "document.documentElement.classList.remove('mf-print-export');document.getElementById('mf-columns')?.remove();document.getElementById('mf-pdf-page')?.remove();";

pub async fn prepare_print_export(win: &WebviewWindow) -> Result<(), String> {
    win.eval(PREPARE_EXPORT_JS).map_err(|e| e.to_string())?;
    tokio::time::sleep(Duration::from_millis(150)).await;
    Ok(())
}

pub fn cleanup_print_export(win: &WebviewWindow) {
    let _ = win.eval(CLEANUP_EXPORT_JS);
}

// Let WebKit lay out line breaks and images before taking one PDF rectangle
// per column. Never wait synchronously on the WebView thread.
const LAYOUT: &str = r#"(() => {
 const body=document.querySelector('.preview-scroll .markdown-body');
 if (!body) return 0;
 const style=document.createElement('style');
 style.id='mf-columns';
 style.textContent=`html.mf-print-export .preview-scroll .markdown-body {
 position:absolute!important;left:0!important;top:0!important;margin:0!important;
 width:710px!important;height:1020px!important;column-width:710px;column-gap:84px;
 column-fill:auto;overflow:visible!important;overflow-wrap:anywhere;}
 .markdown-body img,.markdown-body svg {max-height:1000px!important;max-width:100%!important;object-fit:contain;break-inside:avoid}
 .markdown-body pre {white-space:pre-wrap!important;overflow-wrap:anywhere}
 .markdown-body tr {break-inside:avoid}`;
 document.head.appendChild(style);
 const box=body.getBoundingClientRect();
 style.textContent+=`html.mf-print-export .markdown-body {translate:${-box.left+42}px ${-box.top+51}px}`;
 return Math.ceil((body.scrollWidth+84)/794);
})()"#;

async fn pages(win: &WebviewWindow) -> Result<usize, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    win.with_webview(move |w| unsafe {
        let tx = Mutex::new(Some(tx));
        let callback = RcBlock::new(move |value: *mut AnyObject, error: *mut NSError| {
            let count: usize = if value.is_null() || !error.is_null() {
                0
            } else {
                msg_send![value, unsignedIntegerValue]
            };
            if let Some(tx) = tx.lock().unwrap().take() {
                let _ = tx.send(count);
            }
        });
        let wk = &*w.inner().cast::<WKWebView>();
        wk.evaluateJavaScript_completionHandler(&NSString::from_str(LAYOUT), Some(&callback));
    })
    .map_err(|e| e.to_string())?;
    let n = rx.await.map_err(|e| e.to_string())?;
    if n == 0 {
        return Err("No preview to export".into());
    }
    Ok(n)
}

async fn page(win: &WebviewWindow, index: usize) -> Result<Vec<u8>, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    win.with_webview(move |w| unsafe {
        let tx = Mutex::new(Some(tx));
        let callback = RcBlock::new(move |value: *mut NSData, error: *mut NSError| {
            let data = if value.is_null() || !error.is_null() {
                None
            } else {
                Some((*value).to_vec())
            };
            if let Some(tx) = tx.lock().unwrap().take() {
                let _ = tx.send(data);
            }
        });
        let config = WKPDFConfiguration::new(MainThreadMarker::new().unwrap());
        config.setRect(NSRect::new(
            NSPoint::new(794. * index as f64, 0.),
            NSSize::new(794., 1122.),
        ));
        let wk = &*w.inner().cast::<WKWebView>();
        wk.createPDFWithConfiguration_completionHandler(Some(&config), &callback);
    })
    .map_err(|e| e.to_string())?;
    rx.await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "WebKit PDF failed".into())
}

async fn render(win: &WebviewWindow) -> Result<Vec<u8>, String> {
    let n = pages(win).await?;
    let mut documents = Vec::new();
    for i in 0..n {
        documents.push(page(win, i).await?);
    }
    // PDFDocument retains inserted pages. Keep all Objective-C objects local.
    unsafe {
        let merged: Retained<AnyObject> = msg_send![class!(PDFDocument), new];
        for (i, bytes) in documents.into_iter().enumerate() {
            let data = NSData::from_vec(bytes);
            let alloc: objc2::rc::Allocated<AnyObject> = msg_send![class!(PDFDocument), alloc];
            let doc: Option<Retained<AnyObject>> = msg_send![alloc,initWithData:&*data];
            let doc = doc.ok_or("Invalid PDF")?;
            let page: Option<Retained<AnyObject>> = msg_send![&*doc,pageAtIndex:0usize];
            let page = page.ok_or("Missing page")?;
            let _: () = msg_send![&*merged,insertPage:&*page,atIndex:i];
        }
        let bytes: Option<Retained<NSData>> = msg_send![&*merged, dataRepresentation];
        Ok(bytes.ok_or("Cannot combine PDF pages")?.to_vec())
    }
}

pub async fn write_webview_pdf(win: &WebviewWindow, dest: &Path) -> Result<(), String> {
    prepare_print_export(win).await?;
    let result = tokio::time::timeout(Duration::from_secs(120), render(win)).await;
    cleanup_print_export(win);
    let bytes = result.map_err(|_| "PDF timeout")??;
    use std::io::Write;
    let mut tmp = tempfile::NamedTempFile::new_in(dest.parent().ok_or("Invalid destination")?)
        .map_err(|e| e.to_string())?;
    tmp.write_all(&bytes).map_err(|e| e.to_string())?;
    tmp.persist(dest).map_err(|e| e.to_string())?;
    Ok(())
}
