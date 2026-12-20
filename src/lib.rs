//! Ferrite: a native Windows 11 system tuner, cleaner, and diagnostic toolkit.
//!
//! Platform-independent logic (cleanup, command parsing, hashing, VirusTotal
//! response handling, and formatting) is always compiled so it can be tested
//! on any host. Windows-only modules are gated with `cfg(windows)`.

pub mod cleaner;
#[cfg(windows)]
pub mod diagnostics;
pub mod processes;
#[cfg(windows)]
pub mod secrets;
pub mod uninstaller;
pub mod util;
pub mod virustotal;
#[cfg(windows)]
pub mod ui;
#[cfg(windows)]
pub mod winutil;
