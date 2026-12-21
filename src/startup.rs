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
    Impact,
    Command,
}

/// Row order for the startup table. Ties fall back to name A to Z, then ID.
pub fn sort_indices(entries: &[StartupEntry], key: StartupSortKey, desc: bool) -> Vec<usize> {
    sort_indices_with_impact(entries, key, desc, &std::collections::HashMap::new())
}

/// Row order with startup impact summaries keyed by entry ID. Entries without
/// impact data sort as the lowest value.
pub fn sort_indices_with_impact(
    entries: &[StartupEntry],
    key: StartupSortKey,
    desc: bool,
    impact: &std::collections::HashMap<String, StartupImpactSummary>,
) -> Vec<usize> {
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
            StartupSortKey::Impact => {
                let value = |entry: &StartupEntry| {
                    impact
                        .get(&entry.id)
                        .and_then(|summary| summary.latest_ms)
                        .unwrap_or(0)
                };
                value(a).cmp(&value(b))
            }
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

// ---------------------------------------------------------------------------
// Startup impact (Diagnostics-Performance Event ID 101)
// ---------------------------------------------------------------------------

/// One startup app event from the local Diagnostics-Performance log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartupImpactRecord {
    pub name: String,
    pub friendly_name: String,
    pub path: String,
    pub total_ms: u64,
    pub degradation_ms: Option<u64>,
    /// Unix time (UTC) when the event was logged, when present.
    pub logged_unix: Option<u64>,
}

impl StartupImpactRecord {
    /// Delay Windows attributed to this app, falling back to total launch time.
    pub fn impact_ms(&self) -> u64 {
        self.degradation_ms.unwrap_or(self.total_ms)
    }

    pub fn label(&self) -> String {
        if !self.friendly_name.is_empty() {
            self.friendly_name.clone()
        } else if !self.name.is_empty() {
            self.name.clone()
        } else {
            self.path.clone()
        }
    }
}

/// Summary of startup log events that match one startup entry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StartupImpactSummary {
    pub latest_ms: Option<u64>,
    pub average_ms: Option<u64>,
    pub samples: usize,
    pub last_logged_unix: Option<u64>,
}

/// Compact duration for startup impact values.
pub fn format_impact_ms(ms: u64) -> String {
    if ms < 1_000 {
        format!("{ms} ms")
    } else if ms < 60_000 {
        format!("{:.2} s", ms as f64 / 1_000.0)
    } else {
        let secs = ms / 1_000;
        format!("{}m {:02}s", secs / 60, secs % 60)
    }
}

fn decode_xml_entity(entity: &str) -> Option<char> {
    match entity {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ => {
            let number = entity.strip_prefix("#x").or_else(|| entity.strip_prefix("#X"))?;
            u32::from_str_radix(number, 16).ok().and_then(char::from_u32)
        }
    }
}

fn unescape_xml(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(position) = rest.find('&') {
        out.push_str(&rest[..position]);
        let after = &rest[position + 1..];
        if let Some(end) = after.find(';').filter(|end| *end <= 16) {
            let entity = &after[..end];
            let decoded = decode_xml_entity(entity).or_else(|| {
                entity
                    .strip_prefix('#')
                    .and_then(|number| number.parse::<u32>().ok())
                    .and_then(char::from_u32)
            });
            match decoded {
                Some(ch) => out.push(ch),
                None => {
                    out.push('&');
                    out.push_str(entity);
                    out.push(';');
                }
            }
            rest = &after[end + 1..];
        } else {
            out.push('&');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

fn attr_value<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let lower = text.to_ascii_lowercase();
    let needle = name.to_ascii_lowercase();
    let mut search_from = 0usize;
    while let Some(offset) = lower[search_from..].find(&needle) {
        let start = search_from + offset;
        let before_ok = start == 0
            || lower.as_bytes()[start - 1].is_ascii_whitespace()
            || lower.as_bytes()[start - 1] == b'<';
        let after_name = start + needle.len();
        if before_ok {
            let tail = &text[after_name..];
            let trimmed = tail.trim_start();
            if let Some(after_eq) = trimmed.strip_prefix('=') {
                let after_eq = after_eq.trim_start();
                let quote = after_eq.chars().next()?;
                if quote == '"' || quote == '\'' {
                    let value = &after_eq[1..];
                    let end = value.find(quote)?;
                    return Some(&value[..end]);
                }
            }
        }
        search_from = start + needle.len();
        if search_from >= lower.len() {
            break;
        }
    }
    None
}

fn event_blocks(xml: &str) -> Vec<&str> {
    let mut blocks = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find("<Event") {
        let after_name = start + "<Event".len();
        let boundary = rest.as_bytes().get(after_name).copied();
        if !matches!(boundary, Some(b' ') | Some(b'>') | Some(b'\t') | Some(b'\r') | Some(b'\n')) {
            rest = &rest[after_name..];
            continue;
        }
        let tail = &rest[after_name..];
        let Some(end) = tail.find("</Event>") else {
            break;
        };
        blocks.push(&tail[..end]);
        rest = &tail[end + "</Event>".len()..];
    }
    blocks
}

fn parse_event_data(block: &str) -> std::collections::HashMap<String, String> {
    let mut fields = std::collections::HashMap::new();
    let mut rest = block;
    while let Some(start) = rest.find("<Data") {
        let after_name = start + "<Data".len();
        if !matches!(rest.as_bytes().get(after_name), Some(b' ') | Some(b'>') | Some(b'\t') | Some(b'\r') | Some(b'\n')) {
            rest = &rest[after_name..];
            continue;
        }
        let tail = &rest[after_name..];
        let Some(open_end) = tail.find('>') else {
            break;
        };
        let open_tag = &tail[..open_end];
        let self_closing = open_tag.trim_end().ends_with('/');
        let value_and_rest = &tail[open_end + 1..];
        let (value, next) = if self_closing {
            ("", value_and_rest)
        } else if let Some(close) = value_and_rest.find("</Data>") {
            (&value_and_rest[..close], &value_and_rest[close + "</Data>".len()..])
        } else {
            break;
        };
        if let Some(name) = attr_value(open_tag, "Name") {
            fields.insert(name.to_string(), unescape_xml(value.trim()));
        }
        rest = next;
    }
    fields
}

fn parse_time_created(block: &str) -> Option<u64> {
    let start = block.find("<TimeCreated")?;
    let tail = &block[start..];
    let end = tail.find('>')?;
    let tag = &tail[..end];
    crate::util::parse_iso_utc_secs(attr_value(tag, "SystemTime")?)
}

/// Parse `wevtutil qe ... /f:xml` output for Event ID 101. Unknown or
/// malformed values are skipped; one bad event does not discard the rest.
pub fn parse_startup_impact_xml(xml: &str) -> Vec<StartupImpactRecord> {
    let mut records = Vec::new();
    for block in event_blocks(xml) {
        let fields = parse_event_data(block);
        let field = |name: &str| fields.get(name).map(|value| value.trim()).unwrap_or("");
        let total = field("TotalTime").parse::<u64>().ok();
        let degradation = field("DegradationTime").parse::<u64>().ok();
        let Some(total_ms) = total.or(degradation) else {
            continue;
        };
        let name = crate::util::truncate_chars(&crate::util::clean_inline(field("Name")), 160);
        let friendly_name = crate::util::truncate_chars(
            &crate::util::clean_inline(field("FriendlyName")),
            160,
        );
        let path = crate::util::truncate_chars(&crate::util::clean_inline(field("Path")), 400);
        if name.is_empty() && friendly_name.is_empty() && path.is_empty() {
            continue;
        }
        let logged_unix = parse_time_created(block)
            .or_else(|| crate::util::parse_iso_utc_secs(field("StartTime")));
        records.push(StartupImpactRecord {
            name,
            friendly_name,
            path,
            total_ms,
            degradation_ms: degradation,
            logged_unix,
        });
    }
    records.sort_by(|a, b| {
        b.logged_unix
            .unwrap_or(0)
            .cmp(&a.logged_unix.unwrap_or(0))
    });
    records.truncate(200);
    records
}

fn normalize_path(text: &str) -> String {
    text.trim()
        .trim_matches('"')
        .replace('/', "\\")
        .trim_start_matches("\\??\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

fn expand_env_percent(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        if let Some(end) = after.find('%') {
            let name = &after[..end];
            let expanded = if name.is_empty() {
                None
            } else {
                std::env::var(name).ok()
            };
            match expanded {
                Some(value) => out.push_str(&value),
                None => {
                    out.push('%');
                    out.push_str(name);
                    out.push('%');
                }
            }
            rest = &after[end + 1..];
        } else {
            out.push('%');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

/// Extract the executable path from a startup command line, without arguments.
pub fn command_executable(command: &str) -> String {
    let command = expand_env_percent(command.trim());
    if let Some(rest) = command.strip_prefix('"') {
        if let Some(end) = rest.find('"') {
            return rest[..end].trim().to_string();
        }
    }
    // Unquoted commands can contain spaces (for example `C:\Program Files\App\app.exe -minimized`).
    let lower = command.to_lowercase();
    if let Some(exe_end) = lower.find(".exe") {
        let end = exe_end + 4;
        let candidate = command[..end].trim();
        // Ignore an .exe that appears inside an argument (e.g. `rundll32 foo.dll,Entry`).
        if !candidate.is_empty() {
            return candidate.to_string();
        }
    }
    command
        .split_whitespace()
        .next()
        .unwrap_or("")
        .trim_matches('"')
        .to_string()
}

fn basename(path: &str) -> String {
    let clean = path.trim().trim_end_matches(['\\', '/']);
    clean
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(clean)
        .to_string()
}

fn stem(name: &str) -> String {
    let lower = name.to_lowercase();
    if lower.ends_with(".exe") || lower.ends_with(".lnk") {
        name[..name.len() - 4].to_string()
    } else {
        name.to_string()
    }
}

fn record_matches(entry: &StartupEntry, record: &StartupImpactRecord) -> bool {
    let entry_name = entry.name.trim().to_lowercase();
    let entry_path = if let Some(path) = &entry.path {
        normalize_path(&path.to_string_lossy())
    } else {
        normalize_path(&command_executable(&entry.command))
    };
    let entry_basename = basename(&entry_path);
    let entry_stem = stem(&entry_basename);
    let record_path = normalize_path(&record.path);
    let record_basename = basename(&record_path);
    let record_stem = stem(&record_basename);
    if !entry_path.is_empty() && !record_path.is_empty() {
        if entry_path == record_path {
            return true;
        }
        // Two different executables can share a name (for example Update.exe),
        // so a full path mismatch rules the record out. A startup-folder
        // shortcut (.lnk) is the exception: its name differs from the target.
        let shortcut = entry_basename.ends_with(".lnk") || record_basename.ends_with(".lnk");
        if !shortcut {
            return false;
        }
    }
    if record.name.eq_ignore_ascii_case(&entry.name)
        || record.friendly_name.eq_ignore_ascii_case(&entry.name)
    {
        return true;
    }
    let meaningful = |value: &str| value.len() >= 3;
    if meaningful(&record_basename) {
        if record_basename == entry_basename
            || record_basename == entry_name
            || record_basename == format!("{entry_name}.exe")
        {
            return true;
        }
        if meaningful(&record_stem)
            && (record_stem == entry_stem || record_stem == entry_name)
        {
            return true;
        }
    }
    if meaningful(&entry_stem) {
        if record.name.eq_ignore_ascii_case(&entry_stem)
            || record.friendly_name.eq_ignore_ascii_case(&entry_stem)
        {
            return true;
        }
    }
    false
}

/// Build the impact summary for one startup entry from parsed log records.
pub fn impact_summary(
    entry: &StartupEntry,
    records: &[StartupImpactRecord],
) -> Option<StartupImpactSummary> {
    let matching: Vec<&StartupImpactRecord> = records
        .iter()
        .filter(|record| record_matches(entry, record))
        .collect();
    if matching.is_empty() {
        return None;
    }
    let total: u64 = matching.iter().map(|record| record.impact_ms()).sum();
    let average = total / matching.len() as u64;
    let newest = matching.iter().max_by(|a, b| {
        a.logged_unix
            .unwrap_or(0)
            .cmp(&b.logged_unix.unwrap_or(0))
            .then_with(|| a.impact_ms().cmp(&b.impact_ms()))
    });
    Some(StartupImpactSummary {
        latest_ms: newest.map(|record| record.impact_ms()),
        average_ms: Some(average),
        samples: matching.len(),
        last_logged_unix: matching.iter().filter_map(|record| record.logged_unix).max(),
    })
}

/// Read recent startup app events from the local Diagnostics-Performance log.
/// This is read-only and never changes the log or Windows settings.
#[cfg(windows)]
pub fn query_startup_impact() -> Result<Vec<StartupImpactRecord>, String> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let program = winutil::system32_dir().join("wevtutil.exe");
    if !program.is_file() {
        return Err("Windows Event Log tool (wevtutil.exe) was not found.".to_string());
    }
    let output = Command::new(program)
        .args([
            "qe",
            "Microsoft-Windows-Diagnostics-Performance/Operational",
            "/q:*[System[(EventID=101)]]",
            "/c:200",
            "/rd:true",
            "/f:xml",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|error| format!("Could not run wevtutil.exe: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let message = if !stderr.is_empty() { stderr } else { stdout };
        if message.to_lowercase().contains("no events") {
            return Ok(Vec::new());
        }
        return Err(if message.is_empty() {
            "Windows Event Log did not return startup impact data.".to_string()
        } else {
            message
        });
    }
    let text = String::from_utf8_lossy(&output.stdout);
    Ok(parse_startup_impact_xml(&text))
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

    fn sample_xml() -> &'static str {
        r#"<Event xmlns='http://schemas.microsoft.com/win/2004/08/events/event'>
            <System><TimeCreated SystemTime='2026-12-20T15:30:45.1234567Z'/></System>
            <EventData>
                <Data Name='Name'>Spotify</Data>
                <Data Name='FriendlyName'>Spotify &amp; Friends</Data>
                <Data Name='Path'>C:\Users\Demo\AppData\Roaming\Spotify\Spotify.exe</Data>
                <Data Name='TotalTime'>4200</Data>
                <Data Name='DegradationTime'>1500</Data>
                <Data Name='StartTime'>2026-12-20T15:30:00.0000000Z</Data>
            </EventData>
        </Event>
        <Event>
            <System><TimeCreated SystemTime="2026-12-19T10:00:00Z"/></System>
            <EventData>
                <Data Name="Name">Steam</Data>
                <Data Name="Path">C:\Program Files (x86)\Steam\steam.exe</Data>
                <Data Name="TotalTime">9000</Data>
            </EventData>
        </Event>
        <Event><EventData><Data Name='Name'>Broken</Data><Data Name='TotalTime'>not a number</Data></EventData></Event>"#
    }

    #[test]
    fn parses_startup_impact_xml_events() {
        let records = parse_startup_impact_xml(sample_xml());
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].name, "Spotify");
        assert_eq!(records[0].friendly_name, "Spotify & Friends");
        assert_eq!(records[0].total_ms, 4200);
        assert_eq!(records[0].degradation_ms, Some(1500));
        assert_eq!(records[0].impact_ms(), 1500);
        assert_eq!(records[0].logged_unix, Some(1_797_780_645));
        assert_eq!(records[1].name, "Steam");
        assert_eq!(records[1].impact_ms(), 9000);
        assert_eq!(records[1].logged_unix, Some(1_797_674_400));
        assert!(parse_startup_impact_xml("<Event></Event>").is_empty());
        assert!(parse_startup_impact_xml("not xml").is_empty());
    }

    #[test]
    fn matches_startup_entries_and_summarizes_impact() {
        let records = parse_startup_impact_xml(sample_xml());
        let spotify = entry(
            "run-user|Spotify",
            "Spotify",
            "\"C:\\Users\\Demo\\AppData\\Roaming\\Spotify\\Spotify.exe\" --autostart",
            StartupSource::RunUser,
            true,
        );
        let summary = impact_summary(&spotify, &records).expect("summary");
        assert_eq!(summary.latest_ms, Some(1500));
        assert_eq!(summary.average_ms, Some(1500));
        assert_eq!(summary.samples, 1);
        assert_eq!(summary.last_logged_unix, Some(1_797_780_645));

        let steam_path = "C:\\ProgramData\\Microsoft\\Windows\\Start Menu\\Programs\\Startup\\Steam.lnk";
        let mut steam = entry(
            "folder-user|Steam.lnk",
            "Steam.lnk",
            steam_path,
            StartupSource::FolderUser,
            true,
        );
        steam.path = Some(std::path::PathBuf::from(steam_path));
        let summary = impact_summary(&steam, &records).expect("summary");
        assert_eq!(summary.latest_ms, Some(9000));
        assert_eq!(summary.average_ms, Some(9000));

        let unrelated = entry("run-user|Update", "Update", "C:\\Tools\\update.exe", StartupSource::RunUser, true);
        assert_eq!(impact_summary(&unrelated, &records), None);
        assert_eq!(command_executable("\"C:\\Program Files\\My App\\app.exe\" -min"), "C:\\Program Files\\My App\\app.exe");
        assert_eq!(command_executable("C:\\Program Files\\My App\\app.exe --min"), "C:\\Program Files\\My App\\app.exe");
    }

    #[test]
    fn matches_shared_executable_names_by_path_only() {
        let records = parse_startup_impact_xml(
            r#"<Event><EventData>
                <Data Name='Name'>Update.exe</Data>
                <Data Name='Path'>C:\Users\Demo\AppData\Local\Discord\Update.exe</Data>
                <Data Name='TotalTime'>3000</Data>
                <Data Name='DegradationTime'>1200</Data>
            </EventData></Event>"#,
        );
        let discord = entry(
            "run-user|Discord",
            "Discord",
            "\"C:\\Users\\Demo\\AppData\\Local\\Discord\\Update.exe\" --processStart Discord.exe",
            StartupSource::RunUser,
            true,
        );
        let teams = entry(
            "run-user|Teams",
            "Teams",
            "\"C:\\Users\\Demo\\AppData\\Local\\Microsoft\\Teams\\Update.exe\" --processStart Teams.exe",
            StartupSource::RunUser,
            true,
        );
        let same_name_other_path = entry(
            "run-user|Update",
            "Update.exe",
            "C:\\Tools\\Update.exe",
            StartupSource::RunUser,
            true,
        );
        let summary = impact_summary(&discord, &records).expect("discord summary");
        assert_eq!(summary.latest_ms, Some(1200));
        assert_eq!(summary.samples, 1);
        assert_eq!(impact_summary(&teams, &records), None);
        assert_eq!(impact_summary(&same_name_other_path, &records), None);
    }

    #[test]
    fn formats_impact_and_sorts_by_impact() {
        assert_eq!(format_impact_ms(250), "250 ms");
        assert_eq!(format_impact_ms(1_500), "1.50 s");
        assert_eq!(format_impact_ms(65_000), "1m 05s");
        let entries = vec![
            entry("slow", "Slow", "C:\\slow.exe", StartupSource::RunUser, true),
            entry("none", "None", "C:\\none.exe", StartupSource::RunUser, true),
            entry("fast", "Fast", "C:\\fast.exe", StartupSource::RunUser, true),
        ];
        let mut impact = std::collections::HashMap::new();
        impact.insert(
            "slow".to_string(),
            StartupImpactSummary { latest_ms: Some(5000), average_ms: Some(4000), samples: 2, last_logged_unix: None },
        );
        impact.insert(
            "fast".to_string(),
            StartupImpactSummary { latest_ms: Some(900), average_ms: Some(800), samples: 3, last_logged_unix: None },
        );
        let sorted = sort_indices_with_impact(&entries, StartupSortKey::Impact, false, &impact);
        let ids: Vec<&str> = sorted.iter().map(|&index| entries[index].id.as_str()).collect();
        assert_eq!(ids, vec!["none", "fast", "slow"]);
        let sorted = sort_indices_with_impact(&entries, StartupSortKey::Impact, true, &impact);
        let ids: Vec<&str> = sorted.iter().map(|&index| entries[index].id.as_str()).collect();
        assert_eq!(ids, vec!["slow", "fast", "none"]);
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
