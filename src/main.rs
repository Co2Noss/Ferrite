#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(windows)]
fn main() -> eframe::Result<()> {
    ferrite::ui::run()
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Ferrite is a native Windows 11 application. Build it on Windows, or for the Windows target.");
    std::process::exit(1);
}
