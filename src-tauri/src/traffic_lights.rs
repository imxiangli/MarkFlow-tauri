//! Place the macOS close / minimize / zoom buttons where Electron's
//! `trafficLightPosition: { x: 14, y: 12 }` puts them.
//!
//! Tao's built-in inset only moves the buttons horizontally and leaves their
//! vertical origin alone, so on current macOS they sit too high in the title bar.

use objc2::msg_send;
use objc2_app_kit::{NSWindow, NSWindowButton};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use std::time::Duration;
use tauri::{Manager, WebviewWindow};

const LEFT: f64 = 14.0;
/// System circles are 14pt. A single step down to 13pt; 12pt reads too small next to the sidebar button.
const DIAMETER: f64 = 13.0;
/// Center-to-center pitch (8pt gap).
const PITCH: f64 = 21.0;
/// Visual top of the circles in the 32pt title bar (was 7pt in the 28pt bar).
const TOP: f64 = 9.0;
/// Marks a button whose coordinate system was already scaled. `scaleUnitSquareToSize:` multiplies.
const SCALED_TAG: isize = 0x4D46;

pub fn position_now_and_soon(win: &WebviewWindow) {
    position(win);
    let app = win.app_handle().clone();
    let label = win.label().to_string();
    std::thread::spawn(move || {
        for delay in [50, 200] {
            std::thread::sleep(Duration::from_millis(delay));
            let app = app.clone();
            let label = label.clone();
            let app_in_callback = app.clone();
            let _ = app.run_on_main_thread(move || {
                if let Some(win) = app_in_callback.get_webview_window(&label) {
                    position(&win);
                }
            });
        }
    });
}

pub fn position(win: &WebviewWindow) {
    let Ok(ptr) = win.ns_window() else {
        return;
    };
    unsafe {
        place(&*(ptr as *mut NSWindow));
    }
}

unsafe fn place(window: &NSWindow) {
    let Some(close) = window.standardWindowButton(NSWindowButton::CloseButton) else {
        return;
    };
    let Some(miniaturize) = window.standardWindowButton(NSWindowButton::MiniaturizeButton) else {
        return;
    };
    let Some(zoom) = window.standardWindowButton(NSWindowButton::ZoomButton) else {
        return;
    };

    for button in [&close, &miniaturize, &zoom] {
        let tag: isize = msg_send![button, tag];
        if tag == SCALED_TAG {
            continue;
        }
        let width = frame(button).size.width;
        if width > DIAMETER + 0.5 {
            let scale = DIAMETER / width;
            let _: () = msg_send![button, scaleUnitSquareToSize: NSSize::new(scale, scale)];
        }
        let _: () = msg_send![button, setTag: SCALED_TAG];
    }

    let Some(parent) = superview(&close) else {
        return;
    };
    let parent_height = frame(&parent).size.height;
    let height = frame(&close).size.height;
    let y = parent_height - TOP - height;

    for (i, button) in [close, miniaturize, zoom].iter().enumerate() {
        set_origin(
            button,
            NSPoint {
                x: LEFT + i as f64 * PITCH,
                y,
            },
        );
    }
}

unsafe fn frame(view: &objc2::runtime::AnyObject) -> NSRect {
    msg_send![view, frame]
}

unsafe fn superview(view: &objc2::runtime::AnyObject) -> Option<objc2::rc::Retained<objc2_app_kit::NSView>> {
    msg_send![view, superview]
}

unsafe fn set_origin(view: &objc2::runtime::AnyObject, origin: NSPoint) {
    let _: () = msg_send![view, setFrameOrigin: origin];
}
