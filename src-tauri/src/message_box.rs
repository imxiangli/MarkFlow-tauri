//! AppKit can present all four close actions on one sheet. The dialog plugin
//! only supports up to three buttons, and its boolean result loses the choice.
use block2::RcBlock;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSAlertStyle, NSModalResponse, NSWindow};
use objc2_foundation::NSString;
use serde::Deserialize;
use std::cell::Cell;
use tauri::WebviewWindow;
use tokio::sync::oneshot;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageBoxOptions {
    #[serde(rename = "type")]
    kind: Option<String>,
    message: String,
    detail: Option<String>,
    buttons: Vec<String>,
    #[serde(default)]
    default_id: usize,
    cancel_id: Option<usize>,
}

impl MessageBoxOptions {
    fn cancel_id(&self) -> usize {
        self.cancel_id
            .unwrap_or_else(|| self.buttons.len().saturating_sub(1))
    }

    fn button_index(&self, response: NSModalResponse) -> usize {
        // AppKit returns buttons in insertion order, independent of visual order.
        response
            .checked_sub(NSAlertFirstButtonReturn)
            .and_then(|i| usize::try_from(i).ok())
            .filter(|&i| i < self.buttons.len())
            .unwrap_or_else(|| self.cancel_id())
    }
}

#[tauri::command]
pub async fn mf_show_message_box(window: WebviewWindow, options: MessageBoxOptions) -> usize {
    let cancel = options.cancel_id();
    if options.buttons.is_empty() {
        return cancel;
    }
    let (tx, rx) = oneshot::channel();
    let parent = window.clone();
    let _ = window.run_on_main_thread(move || {
        let (Some(mtm), Ok(ptr)) = (MainThreadMarker::new(), parent.ns_window()) else {
            return;
        };
        // Tauri owns the NSWindow. Only borrow it here on the AppKit thread.
        let Some(parent) = (unsafe { ptr.cast::<NSWindow>().as_ref() }) else {
            return;
        };
        let alert = NSAlert::new(mtm);
        alert.setAlertStyle(match options.kind.as_deref() {
            Some("warning") => NSAlertStyle::Warning,
            Some("error") => NSAlertStyle::Critical,
            _ => NSAlertStyle::Informational,
        });
        // In a development build there is no app bundle to supply NSAlert's icon.
        #[cfg(debug_assertions)]
        if let Some(icon) =
            objc2_app_kit::NSApplication::sharedApplication(mtm).applicationIconImage()
        {
            unsafe { alert.setIcon(Some(&icon)) };
        }
        alert.setMessageText(&NSString::from_str(&options.message));
        if let Some(detail) = &options.detail {
            alert.setInformativeText(&NSString::from_str(detail));
        }
        for (i, label) in options.buttons.iter().enumerate() {
            let button = alert.addButtonWithTitle(&NSString::from_str(label));
            // Assign keys by index, including when the app and OS languages differ.
            if i == options.default_id {
                button.setKeyEquivalent(&NSString::from_str("\r"));
            } else if i == cancel {
                button.setKeyEquivalent(&NSString::from_str("\x1b"));
            } else if i == 0 {
                button.setKeyEquivalent(&NSString::from_str(""));
            }
        }
        let sender = Cell::new(Some(tx));
        let completion = RcBlock::new(move |response: NSModalResponse| {
            if let Some(tx) = sender.take() {
                let _ = tx.send(options.button_index(response));
            }
        });
        alert.beginSheetModalForWindow_completionHandler(parent, Some(&completion));
    });
    rx.await.unwrap_or(cancel)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn every_close_button_round_trips_and_dismissal_cancels() {
        for buttons in [
            vec!["保存", "不保存", "取消"],
            vec!["全部保存", "暂存", "不保存", "取消"],
        ] {
            let options: MessageBoxOptions = serde_json::from_value(json!({
                "buttons": buttons, "message": "是否保存？", "defaultId": 0,
                "cancelId": buttons.len() - 1
            }))
            .unwrap();
            for i in 0..buttons.len() {
                assert_eq!(
                    options.button_index(NSAlertFirstButtonReturn + i as isize),
                    i
                );
            }
            for code in [-1, 0, 1, 999, 1004] {
                assert_eq!(options.button_index(code), buttons.len() - 1);
            }
        }
    }
}
