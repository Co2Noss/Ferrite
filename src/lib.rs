//! Ferrite: the Swiss Army knife for Windows 11.
//!
//! Platform-independent logic (cleanup, command parsing, hashing, VirusTotal
//! response handling, and formatting) is always compiled so it can be tested
//! on any host. Windows-only modules are gated with `cfg(windows)`.

pub mod appcache;
#[cfg(windows)]
pub mod bsod;
pub mod cleaner;
#[cfg(windows)]
pub mod diagnostics;
#[cfg(windows)]
pub mod disk;
pub mod eventlog;
pub mod filestools;
pub mod folder_nav;
pub mod fswatch;
pub mod hardware_checks;
pub mod mft;
#[cfg(windows)]
pub mod netusage;
#[cfg(windows)]
pub mod nic;
pub mod overview;
pub mod privacy;
pub mod processes;
pub mod profile;
#[cfg(windows)]
pub mod ram;
pub mod restore;
#[cfg(windows)]
pub mod secrets;
#[cfg(windows)]
pub mod startup;
pub mod uninstaller;
pub mod util;
pub mod savings;
pub mod security;
pub mod speedtest;
pub mod treemap_cache;
pub mod tweaks;
pub mod updates;
pub mod virustotal;
#[cfg(windows)]
pub mod ui;
#[cfg(windows)]
pub mod winutil;
pub mod wmiutil;
