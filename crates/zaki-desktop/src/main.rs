//! `zaki-desktop` : la fenêtre de Zaki Cleaner, sans console sous Windows.

#![forbid(unsafe_code)]
#![windows_subsystem = "windows"]

fn main() -> tauri::Result<()> {
    zaki_desktop::run()
}
