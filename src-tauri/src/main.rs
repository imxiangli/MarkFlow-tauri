// Installed debug builds should also start without a separate console.
#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

fn main() {
    markflow_tauri_lib::run()
}
