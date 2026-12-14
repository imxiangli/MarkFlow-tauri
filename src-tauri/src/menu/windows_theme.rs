use tauri::{AppHandle, Theme};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};

pub(super) fn sync(app: &AppHandle, setting: &str) -> Result<(), String> {
    let theme = match setting {
        "light" => Some(Theme::Light),
        "dark" => Some(Theme::Dark),
        _ => None,
    };
    let handle = app.clone();
    app.run_on_main_thread(move || {
        // Windows draws popup menus using the process preference. Tauri sets
        // the menu bar separately, after it has attached the new menu.
        set_popup_theme(theme);
        handle.set_theme(theme);
    })
    .map_err(|error| error.to_string())
}

fn set_popup_theme(theme: Option<Theme>) {
    // As in Tao's dark_mode module, ordinal 135 has a different ABI on 1809.
    // Use only the module Tao already loaded and fall back to Tauri if absent.
    let version = windows_version::OsVersion::current();
    if version.major != 10 || version.build < 18362 {
        return;
    }
    let mode = match theme {
        Some(Theme::Light) => 3, // ForceLight
        Some(Theme::Dark) => 2,  // ForceDark
        _ => 1,                  // AllowDark (system)
    };
    // SAFETY: On Windows 10 1903+ the UXTheme exports are SetPreferredAppMode
    // (135) and FlushMenuThemes (136). Both are optional and process-local.
    unsafe {
        let module = GetModuleHandleW(windows_sys::w!("uxtheme.dll"));
        if module.is_null() {
            return;
        }
        if let Some(set) = GetProcAddress(module, 135usize as _) {
            let set: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(set);
            if set(mode) != mode {
                if let Some(flush) = GetProcAddress(module, 136usize as _) {
                    let flush: unsafe extern "system" fn() = std::mem::transmute(flush);
                    flush();
                }
            }
        }
    }
}
