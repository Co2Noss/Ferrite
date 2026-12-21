//! Startup app checker and management.
//!
//! Enumerates the standard Run and RunOnce registry keys and the two Startup
//! folders. Enable and disable use the same StartupApproved registry values as
//! Task Manager. Ferrite never deletes startup entries or their files.

use std::fs;
use std::path::PathBuf;

use winreg::enums::*;
use winreg::types::FromRegValue;
use winreg::{RegKey, RegValue, HKEY};

use crate::winutil;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartupSource {
    RunUser,
    RunMachine,
    RunMachine32,
    RunOnceUser,
    RunOnceMachine,
    RunOnceMachine32,
    FolderUser,
    FolderCommon,
}

impl StartupSource {
    pub fn id(self) -> &'static str {
        match self {
            StartupSource::RunUser => "run-user",
            StartupSource::RunMachine => "run-machine",
            StartupSource::RunMachine32 => "run-machine-32",
            StartupSource::RunOnceUser => "run-once-user",
            StartupSource::RunOnceMachine => "run-once-machine",
            StartupSource::RunOnceMachine32 => "run-once-machine-32",
            StartupSource::FolderUser => "folder-user",
            StartupSource::FolderCommon => "folder-common",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            StartupSource::RunUser => "Registry · current user",
            StartupSource::RunMachine => "Registry · all users (64-bit)",
            StartupSource::RunMachine32 => "Registry · all users (32-bit)",
            StartupSource::RunOnceUser => "RunOnce · current user",
            StartupSource::RunOnceMachine => "RunOnce · all users (64-bit)",
            StartupSource::RunOnceMachine32 => "RunOnce · all users (32-bit)",
            StartupSource::FolderUser => "Startup folder · current user",
            StartupSource::FolderCommon => "Startup folder · all users",
        }
    }

    pub fn requires_admin(self) -> bool {
        matches!(
            self,
            StartupSource::RunMachine
                | StartupSource::RunMachine32
                | StartupSource::RunOnceMachine
                | StartupSource::RunOnceMachine32
                | StartupSource::FolderCommon
        )
    }

    fn hive(self) -> HKEY {
        match self {
            StartupSource::RunUser | StartupSource::RunOnceUser | StartupSource::FolderUser => {
                HKEY_CURRENT_USER
            }
            _ => HKEY_LOCAL_MACHINE,
        }
    }

    fn view(self) -> u32 {
        match self {
            StartupSource::RunMachine32
            | StartupSource::RunOnceMachine32 => KEY_WOW64_32KEY,
            _ => KEY_WOW64_64KEY,
        }
    }

    fn approved_key(self) -> &'static str {
        match self {
            StartupSource::RunUser | StartupSource::RunMachine => "Run",
            StartupSource::RunMachine32 => "Run32",
            StartupSource::RunOnceUser | StartupSource::RunOnceMachine => "RunOnce",
            StartupSource::RunOnceMachine32 => "RunOnce32",
            StartupSource::FolderUser | StartupSource::FolderCommon => "StartupFolder",
        }
    }

    fn is_folder(self) -> bool {
        matches!(self, StartupSource::FolderUser | StartupSource::FolderCommon)
    }
}

#[derive(Clone, Debug)]
pub struct StartupEntry {
    pub id: String,
    pub name: String,
    pub command: String,
    pub source: StartupSource,
    pub enabled: bool,
    pub path: Option<PathBuf>,
}

/// Decode a StartupApproved binary value. Missing or empty values mean the
/// entry is enabled. The first byte is even for enabled and odd for disabled
/// (for example 0x02/0x06 enabled, 0x03/0x07 disabled).
pub fn startup_state_from_bytes(bytes: Option<&[u8]>) -> bool {
    match bytes {
        None => true,
        Some([]) => true,
        Some(bytes) => bytes[0] == 0 || bytes[0] & 1 == 0,
    }
}

fn approved_path(source: StartupSource) -> String {
    format!(
        r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\{}",
        source.approved_key()
    )
}

fn approved_state(source: StartupSource, value_name: &str) -> bool {
    let path = approved_path(source);
    let Ok(key) = RegKey::predef(source.hive()).open_subkey_with_flags(
        &path,
        KEY_READ | source.view(),
    ) else {
        return true;
    };
    match key.get_raw_value(value_name) {
        Ok(raw) => startup_state_from_bytes(Some(raw.bytes.as_slice())),
        Err(_) => true,
    }
}

fn collect_registry(source: StartupSource, subkey: &str, entries: &mut Vec<StartupEntry>) {
    let Ok(key) = RegKey::predef(source.hive()).open_subkey_with_flags(
        subkey,
        KEY_READ | source.view(),
    ) else {
        return;
    };
    for value in key.enum_values().flatten() {
        let (name, raw) = value;
        if name.trim().is_empty() {
            continue;
        }
        let command = String::from_reg_value(&raw)
            .unwrap_or_default()
            .trim_matches('\0')
            .trim()
            .to_string();
        if command.is_empty() {
            continue;
        }
        let enabled = approved_state(source, &name);
        entries.push(StartupEntry {
            id: format!("{}|{}", source.id(), name),
            name,
            command,
            source,
            enabled,
            path: None,
        });
    }
}

fn collect_folder(source: StartupSource, entries: &mut Vec<StartupEntry>) {
    let folder = match source {
        StartupSource::FolderUser => {
            winutil::known_folder(&windows::Win32::UI::Shell::FOLDERID_Startup)
        }
        StartupSource::FolderCommon => {
            winutil::known_folder(&windows::Win32::UI::Shell::FOLDERID_CommonStartup)
        }
        _ => None,
    };
    let Some(folder) = folder else {
        return;
    };
    let Ok(read_dir) = fs::read_dir(&folder) else {
        return;
    };
    for entry in read_dir.flatten() {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.eq_ignore_ascii_case("desktop.ini") {
            continue;
        }
        let enabled = approved_state(source, &name);
        entries.push(StartupEntry {
            id: format!("{}|{}", source.id(), name),
            name,
            command: path.to_string_lossy().into_owned(),
            source,
            enabled,
            path: Some(path),
        });
    }
}

/// Column used to sort the startup table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartupSortKey {
    Name,
    Source,
    Status,
    Command,
}

/// Row order for the startup table. Ties fall back to name A to Z, then ID.
pub fn sort_indices(entries: &[StartupEntry], key: StartupSortKey, desc: bool) -> Vec<usize> {
    let mut indices: Vec<usize> = (0..entries.len()).collect();
    indices.sort_by(|&left, &right| {
        let a = &entries[left];
        let b = &entries[right];
        let ordering = match key {
            StartupSortKey::Name => {
                a.name.to_lowercase().cmp(&b.name.to_lowercase())
            }
            StartupSortKey::Source => a.source.label().cmp(b.source.label()),
            StartupSortKey::Status => a.enabled.cmp(&b.enabled),
            StartupSortKey::Command => {
                a.command.to_lowercase().cmp(&b.command.to_lowercase())
            }
        };
        let primary = if desc { ordering.reverse() } else { ordering };
        primary
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.id.cmp(&b.id))
    });
    indices
}

/// List all startup entries from the standard locations.
pub fn list_startup_entries() -> Result<Vec<StartupEntry>, String> {
    let mut entries = Vec::new();
    let run = r"Software\Microsoft\Windows\CurrentVersion\Run";
    let run_once = r"Software\Microsoft\Windows\CurrentVersion\RunOnce";
    collect_registry(StartupSource::RunUser, run, &mut entries);
    collect_registry(StartupSource::RunOnceUser, run_once, &mut entries);
    collect_registry(StartupSource::RunMachine, run, &mut entries);
    collect_registry(StartupSource::RunOnceMachine, run_once, &mut entries);
    collect_registry(StartupSource::RunMachine32, run, &mut entries);
    collect_registry(StartupSource::RunOnceMachine32, run_once, &mut entries);
    collect_folder(StartupSource::FolderUser, &mut entries);
    collect_folder(StartupSource::FolderCommon, &mut entries);
    entries.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
    Ok(entries)
}

/// Enable or disable an entry through StartupApproved. The startup value or
/// folder file itself is left untouched.
pub fn set_startup_enabled(entry: &StartupEntry, enabled: bool) -> Result<(), String> {
    if entry.source.requires_admin() && !winutil::is_elevated() {
        return Err(
            "Administrator rights are required to change all-users startup entries. Use Run as administrator."
                .to_string(),
        );
    }
    let path = approved_path(entry.source);
    let root = RegKey::predef(entry.source.hive());
    let key = match root.open_subkey_with_flags(
        &path,
        KEY_READ | KEY_WRITE | entry.source.view(),
    ) {
        Ok(key) => key,
        Err(_) => {
            if entry.source.view() == KEY_WOW64_64KEY {
                root.create_subkey(&path)
                    .map(|(key, _)| key)
                    .map_err(|error| {
                        format!("Could not open the StartupApproved key: {error}")
                    })?
            } else {
                return Err(
                    "Could not open the 32-bit StartupApproved key for this entry.".to_string(),
                );
            }
        }
    };
    let mut bytes = key
        .get_raw_value(&entry.name)
        .map(|raw| raw.bytes)
        .unwrap_or_else(|_| vec![0u8; 12]);
    if bytes.is_empty() {
        bytes = vec![0u8; 12];
    }
    bytes[0] = if enabled { 0x02 } else { 0x03 };
    key.set_raw_value(
        &entry.name,
        &RegValue {
            bytes,
            vtype: RegType::REG_BINARY,
        },
    )
    .map_err(|error| format!("Could not update the startup entry: {error}"))
}

/// True when the entry is a file in a Startup folder.
pub fn is_folder_entry(entry: &StartupEntry) -> bool {
    entry.source.is_folder()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_startup_approved_states() {
        assert!(startup_state_from_bytes(None));
        assert!(startup_state_from_bytes(Some(&[])));
        assert!(startup_state_from_bytes(Some(&[0x02, 0, 0, 0])));
        assert!(startup_state_from_bytes(Some(&[0x06, 0, 0, 0])));
        assert!(!startup_state_from_bytes(Some(&[0x03, 0, 0, 0])));
        assert!(!startup_state_from_bytes(Some(&[0x07, 0, 0, 0])));
    }

    fn entry(id: &str, name: &str, command: &str, source: StartupSource, enabled: bool) -> StartupEntry {
        StartupEntry {
            id: id.to_string(),
            name: name.to_string(),
            command: command.to_string(),
            source,
            enabled,
            path: None,
        }
    }

    #[test]
    fn sorts_startup_entries_by_each_column() {
        let entries = vec![
            entry("b", "Zoom", "C:\\zoom.exe", StartupSource::RunUser, true),
            entry("a", "Alpha", "C:\\zeta.exe", StartupSource::RunMachine, false),
            entry("c", "Alpha", "C:\\beta.exe", StartupSource::FolderUser, true),
        ];
        let names = sort_indices(&entries, StartupSortKey::Name, false);
        assert_eq!(names[2], 0);
        assert_eq!(entries[sort_indices(&entries, StartupSortKey::Name, true)[0]].name, "Zoom");
        let commands = sort_indices(&entries, StartupSortKey::Command, false);
        assert_eq!(entries[commands[0]].command, "C:\\beta.exe");
        let enabled = sort_indices(&entries, StartupSortKey::Status, true);
        assert!(entries[enabled[0]].enabled);
        assert!(!entries[*enabled.last().unwrap()].enabled);
        let sources = sort_indices(&entries, StartupSortKey::Source, false);
        assert!(!entries[sources[0]].source.label().is_empty());
        let mut source_labels: Vec<&str> = sources.iter().map(|&i| entries[i].source.label()).collect();
        let sorted_labels = source_labels.clone();
        source_labels.sort();
        assert_eq!(source_labels, sorted_labels);
    }

    #[test]
    fn source_admin_flags_and_labels_are_consistent() {
        assert!(!StartupSource::RunUser.requires_admin());
        assert!(!StartupSource::FolderUser.requires_admin());
        assert!(StartupSource::RunMachine.requires_admin());
        assert!(StartupSource::FolderCommon.requires_admin());
        for source in [
            StartupSource::RunUser,
            StartupSource::RunMachine,
            StartupSource::RunMachine32,
            StartupSource::RunOnceUser,
            StartupSource::RunOnceMachine,
            StartupSource::RunOnceMachine32,
            StartupSource::FolderUser,
            StartupSource::FolderCommon,
        ] {
            assert!(!source.label().is_empty());
            assert!(!source.id().is_empty());
        }
    }
}
