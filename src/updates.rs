//! Software updates through winget and GPU driver age checks.
//!
//! Everything in this module is synchronous and blocking: the UI must call
//! [`list_upgrades`], [`upgrade_apps`], and [`scan_gpu_drivers`] from background
//! worker threads. Winget runs in the background when the Updates page opens,
//! on an explicit refresh, or on a confirmed update action. Driver links point
//! to official vendor pages only; Ferrite never downloads or installs drivers
//! itself.
//!
//! Parsing, winget failure hints, exit-code formatting, and GPU driver age
//! evaluation are pure helpers so they stay host-tested on every platform.
//! Winget processes, WMI queries, and Windows-specific path lookup sit behind
//! `cfg(windows)`.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

/// Official NVIDIA driver download page.
pub const NVIDIA_DOWNLOADS_URL: &str = "https://www.nvidia.com/Download/index.aspx";
/// Official AMD driver support page.
pub const AMD_DOWNLOADS_URL: &str = "https://www.amd.com/en/support";
/// Official Intel download center.
pub const INTEL_DOWNLOADS_URL: &str =
    "https://www.intel.com/content/www/us/en/download-center/home.html";
/// Windows Settings page for optional updates (including optional drivers).
pub const WINDOWS_OPTIONAL_UPDATES_URL: &str =
    "ms-settings:windowsupdate-optionalupdates";

/// One app listed by `winget upgrade`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpgradeEntry {
    pub name: String,
    pub id: String,
    pub current: String,
    pub available: String,
    pub source: String,
}

/// Result of updating one or more apps with winget.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UpdateOutcome {
    /// Last completed winget process exit code. `None` when winget was missing,
    /// cancelled before a process finished, or timed out without a code.
    pub exit_code: Option<i32>,
    /// True only when every requested app updated with exit code 0.
    pub success: bool,
    pub cancelled: bool,
    /// App IDs that updated successfully.
    pub updated: Vec<String>,
    /// App IDs that failed, were cancelled, or timed out.
    pub failed: Vec<String>,
    /// Friendly summary when something failed or was cancelled.
    pub error: Option<String>,
}

/// GPU driver details read from `Win32_VideoController`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GpuDriverInfo {
    pub name: String,
    pub driver_version: String,
    /// Driver date as `YYYY-MM-DD`, when Windows reported a valid date.
    pub driver_date: Option<String>,
    /// Whole days since the driver date, clamped at zero for future dates.
    pub age_days: Option<i64>,
    /// True when `age_days` is greater than 90.
    pub needs_attention: bool,
}

// ---------------------------------------------------------------------------
// Public entry points
// ---------------------------------------------------------------------------

/// Locate `winget.exe`. Returns `None` when winget is missing or on
/// non-Windows hosts.
pub fn find_winget() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        windows_impl::find_winget()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Run `winget upgrade --accept-source-agreements --disable-interactivity`
/// and parse the upgrade table.
///
/// Blocks until winget exits or the bounded list timeout expires. Call this
/// from a background worker thread.
pub fn list_upgrades() -> Result<Vec<UpgradeEntry>, String> {
    #[cfg(windows)]
    {
        windows_impl::list_upgrades()
    }
    #[cfg(not(windows))]
    {
        Err("winget is only available on Windows.".to_string())
    }
}

/// Update each selected app ID in order with
/// `winget upgrade --id <ID> --silent --accept-source-agreements
/// --accept-package-agreements --disable-interactivity`.
///
/// Combined stdout and stderr lines stream live through `on_output` while each
/// process runs. The call blocks until every app finishes, `cancel` is set, or
/// the per-app timeout expires; call it from a background worker thread.
/// Failures are collected per app so one locked or failed app does not stop
/// the rest of the selection.
pub fn upgrade_apps(
    ids: &[String],
    cancel: &AtomicBool,
    on_output: &mut dyn FnMut(String),
) -> UpdateOutcome {
    #[cfg(windows)]
    {
        windows_impl::upgrade_apps(ids, cancel, on_output)
    }
    #[cfg(not(windows))]
    {
        let _ = (ids, cancel, on_output);
        UpdateOutcome {
            error: Some("winget is only available on Windows.".to_string()),
            ..UpdateOutcome::default()
        }
    }
}

/// Query `Win32_VideoController` for GPU name, driver version, and driver date
/// and evaluate driver age. Blocks on WMI; call from a background thread.
pub fn scan_gpu_drivers() -> Result<Vec<GpuDriverInfo>, String> {
    #[cfg(windows)]
    {
        windows_impl::scan_gpu_drivers()
    }
    #[cfg(not(windows))]
    {
        Err("GPU driver check is only available on Windows.".to_string())
    }
}

// ---------------------------------------------------------------------------
// Pure winget parsing and outcome helpers
// ---------------------------------------------------------------------------

/// Remove ANSI CSI, OSC, and two-byte escape sequences from terminal output.
fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\u{1b}' {
            out.push(ch);
            continue;
        }
        match chars.peek().copied() {
            Some('[') => {
                chars.next();
                for next in chars.by_ref() {
                    if next.is_ascii() && ('@'..='~').contains(&next) {
                        break;
                    }
                }
            }
            Some(']') => {
                chars.next();
                while let Some(next) = chars.next() {
                    if next == '\u{7}' {
                        break;
                    }
                    if next == '\u{1b}' {
                        if chars.peek() == Some(&'\\') {
                            chars.next();
                        }
                        break;
                    }
                }
            }
            Some('(') | Some(')') => {
                chars.next();
                let _ = chars.next();
            }
            Some(_) => {
                chars.next();
            }
            None => {}
        }
    }
    out
}

/// Normalize line endings, carriage-return progress redraws, and backspaces
/// before scanning output for a winget table.
fn normalized_lines(output: &str) -> Vec<String> {
    let stripped = strip_ansi(output);
    let mut text = String::with_capacity(stripped.len());
    let mut chars = stripped.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                text.push('\n');
            }
            '\u{8}' | '\0' => {}
            _ => text.push(ch),
        }
    }
    text.split('\n')
        .map(|line| line.trim_end().to_string())
        .collect()
}

#[derive(Clone, Debug)]
struct HeaderLayout {
    name: usize,
    id: usize,
    version: usize,
    available: usize,
    source: Option<usize>,
}

/// Tokenize a header line into lowercase words with their character offsets.
fn header_tokens(line: &str) -> Vec<(String, usize)> {
    let chars: Vec<char> = line.chars().collect();
    let mut tokens = Vec::new();
    let mut index = 0usize;
    while index < chars.len() {
        while index < chars.len() && chars[index].is_whitespace() {
            index += 1;
        }
        if index >= chars.len() {
            break;
        }
        let start = index;
        while index < chars.len() && !chars[index].is_whitespace() {
            index += 1;
        }
        let word: String = chars[start..index].iter().collect();
        tokens.push((word.to_ascii_lowercase(), start));
    }
    tokens
}

/// Recognize a winget upgrade table header such as
/// `Name  Id  Version  Available  Source`, or the `App Name` variant.
/// Returns character offsets for each column.
fn header_layout(line: &str) -> Option<HeaderLayout> {
    let tokens = header_tokens(line);
    if tokens.len() < 4 {
        return None;
    }
    let id_pos = tokens.iter().position(|(word, _)| word == "id")?;
    let version_pos = tokens
        .iter()
        .position(|(word, _)| word == "version")?;
    let available_pos = tokens
        .iter()
        .position(|(word, _)| word == "available")?;
    if id_pos == 0 || version_pos != id_pos + 1 || available_pos != version_pos + 1 {
        return None;
    }
    // The name column can be labeled "Name" or "App Name".
    if !tokens[..id_pos].iter().any(|(word, _)| word == "name") {
        return None;
    }
    let source = match &tokens[available_pos + 1..] {
        [] => None,
        [(word, position)] if word == "source" => Some(*position),
        _ => return None,
    };
    let name = tokens[0].1;
    let id = tokens[id_pos].1;
    if name >= id {
        return None;
    }
    Some(HeaderLayout {
        name,
        id,
        version: tokens[version_pos].1,
        available: tokens[available_pos].1,
        source,
    })
}

fn is_separator_line(line: &str) -> bool {
    let trimmed = line.trim();
    let dashes = trimmed.chars().filter(|ch| *ch == '-').count();
    dashes >= 3 && trimmed.chars().all(|ch| ch == '-' || ch.is_whitespace())
}

fn parse_table_row(line: &str, layout: &HeaderLayout) -> Option<UpgradeEntry> {
    let chars: Vec<char> = line.chars().collect();
    let column = |start: usize, end: usize| -> String {
        if start >= chars.len() || start >= end {
            return String::new();
        }
        let end = end.min(chars.len());
        chars[start..end]
            .iter()
            .collect::<String>()
            .trim()
            .to_string()
    };
    let name = column(layout.name, layout.id);
    let id = column(layout.id, layout.version);
    let version = column(layout.version, layout.available);
    let available_end = layout.source.unwrap_or(chars.len());
    let available = column(layout.available, available_end.max(layout.available));
    let source = layout
        .source
        .map(|start| column(start, chars.len()))
        .unwrap_or_default();

    // Footer text such as "5 upgrades available." does not align with the
    // columns. Winget IDs never contain spaces, so this also rejects prose.
    if name.is_empty() || id.is_empty() || available.is_empty() {
        return None;
    }
    if id.chars().any(char::is_whitespace) {
        return None;
    }
    Some(UpgradeEntry {
        name,
        id,
        current: version,
        available,
        source,
    })
}

/// Parse the table printed by `winget upgrade`.
///
/// The parser strips ANSI sequences and spinner noise, finds the
/// `Name / Id / Version / Available / Source` header (or the `App Name`
/// variant), reads rows by header column positions until a blank line or
/// footer, and returns rows in output order. Output with no table, including
/// "No installed package found..." messages, returns an empty vector.
pub fn parse_upgrade_table(output: &str) -> Vec<UpgradeEntry> {
    let lines = normalized_lines(output);
    let mut entries = Vec::new();
    let mut index = 0usize;

    while index < lines.len() {
        let Some(layout) = header_layout(&lines[index]) else {
            index += 1;
            continue;
        };
        let mut separator = index + 1;
        while separator < lines.len() && lines[separator].trim().is_empty() {
            separator += 1;
        }
        if separator >= lines.len() || !is_separator_line(&lines[separator]) {
            index += 1;
            continue;
        }

        let mut row = separator + 1;
        while row < lines.len() {
            let line = &lines[row];
            let trimmed = line.trim();
            if trimmed.is_empty() {
                break;
            }
            if is_separator_line(trimmed) {
                row += 1;
                continue;
            }
            let Some(entry) = parse_table_row(line, &layout) else {
                break;
            };
            entries.push(entry);
            row += 1;
        }
        index = row.max(separator + 1);
    }

    entries
}

fn is_spinner_noise(line: &str) -> bool {
    let trimmed = line.trim();
    // Spinner frames arrive as one or two characters (often split by carriage
    // returns). Keep long all-dash table separators so the parser can use them.
    !trimmed.is_empty()
        && trimmed.chars().count() <= 4
        && trimmed
            .chars()
            .all(|ch| matches!(ch, '-' | '\\' | '|' | '/'))
}

/// Clean one streamed output line for both live display and table parsing.
/// Separator lines stay intact; only blank lines and short spinner frames go.
fn clean_stream_line(raw: &str) -> Option<String> {
    let cleaned = strip_ansi(raw);
    let line = cleaned.trim();
    if line.is_empty() || is_spinner_noise(line) {
        return None;
    }
    Some(line.to_string())
}

fn winget_missing_message() -> String {
    "winget was not found. Install or update App Installer from Microsoft Store, then reopen Ferrite and try again.".to_string()
}

fn is_no_upgrade_output(output: &str) -> bool {
    let lower = output.to_ascii_lowercase();
    [
        "no installed package found matching input criteria",
        "no applicable update found",
        "no upgrades available",
        "no updates available",
        "no available upgrade",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
}

fn format_exit_code(code: i32) -> String {
    if code < 0 {
        format!("exit code {code} (0x{:08X})", code as u32)
    } else {
        format!("exit code {code}")
    }
}

fn tail_chars(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        text.to_string()
    } else {
        text.chars().skip(count - max_chars).collect()
    }
}

fn output_tail(output: &str, max_lines: usize) -> String {
    let lines: Vec<&str> = output
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let start = lines.len().saturating_sub(max_lines);
    let joined = lines[start..].join("\n");
    tail_chars(&joined, 1500)
}

fn error_tail_suffix(output: &str) -> String {
    let tail = output_tail(output, 12);
    if tail.is_empty() {
        String::new()
    } else {
        format!("\n\nLast winget output:\n{tail}")
    }
}

/// Turn lines from a failed winget process into one plain-English hint.
fn failure_hint(lines: &[String]) -> String {
    let recent: String = lines
        .iter()
        .rev()
        .take(80)
        .cloned()
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<Vec<_>>()
        .join("\n")
        .to_ascii_lowercase();
    let contains_any = |needles: &[&str]| -> bool {
        needles.iter().any(|needle| recent.contains(needle))
    };

    let locked = contains_any(&[
        "in use",
        "being used",
        "locked",
        "0x80073d02",
        "0x80070020",
        "sharing violation",
        "close the app",
        "close the application",
        "app is running",
        "process is running",
    ]);
    let admin = contains_any(&[
        "requires administrator",
        "administrator privileges",
        "run as administrator",
        "requires admin",
        "elevation",
        "elevated",
        "access denied",
        "0x80070005",
    ]);
    let source = contains_any(&[
        "failed when searching source",
        "unable to connect",
        "network",
        "timed out",
        "0x8a15000f",
        "internet",
    ]);

    let mut hints = Vec::new();
    if locked {
        hints.push("The app or one of its files appears to be in use. Close the app and try again.");
    }
    if admin {
        hints.push("Administrator rights or a UAC prompt may be required. Restart Ferrite as administrator and try again.");
    }
    if hints.is_empty() && source {
        hints.push("winget could not reach a package source. Check the network connection and try again.");
    }
    if hints.is_empty() {
        hints.push("The app may be locked, may need Administrator rights, or winget may have reported a temporary error. Read the output above for details.");
    }
    hints.join(" ")
}

fn clean_ids(ids: &[String]) -> Vec<String> {
    let mut clean: Vec<String> = Vec::new();
    for id in ids {
        let trimmed = id.trim();
        if trimmed.is_empty() || clean.iter().any(|existing| existing == trimmed) {
            continue;
        }
        clean.push(trimmed.to_string());
    }
    clean
}

// ---------------------------------------------------------------------------
// Pure GPU driver helpers
// ---------------------------------------------------------------------------

/// Parse a driver date reported by Windows (plain `YYYYMMDD`, `YYYY-MM-DD`,
/// ISO-8601, or a CIM/DMTF datetime) as Unix seconds in UTC.
pub fn parse_gpu_driver_date_secs(text: &str) -> Option<u64> {
    let trimmed = text.trim().trim_matches('"').trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.len() == 8 && trimmed.bytes().all(|byte| byte.is_ascii_digit()) {
        let iso = format!(
            "{}-{}-{}T00:00:00Z",
            &trimmed[0..4],
            &trimmed[4..6],
            &trimmed[6..8]
        );
        return crate::util::parse_iso_utc_secs(&iso);
    }
    if trimmed.len() == 10
        && trimmed.as_bytes().get(4) == Some(&b'-')
        && trimmed.as_bytes().get(7) == Some(&b'-')
    {
        return crate::util::parse_iso_utc_secs(&format!("{trimmed}T00:00:00Z"));
    }
    crate::security::parse_cim_datetime_utc_secs(trimmed)
        .or_else(|| crate::util::parse_iso_utc_secs(trimmed))
}

fn is_basic_or_remote_display_adapter(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    lower.is_empty()
        || lower.contains("microsoft basic display")
        || lower.contains("microsoft remote display")
        || lower.contains("remote display adapter")
}

fn evaluate_gpu_drivers(
    raw: Vec<(String, String, Option<u64>)>,
    now_unix_secs: u64,
) -> Vec<GpuDriverInfo> {
    let mut drivers = Vec::new();
    for (name, version, date_secs) in raw {
        let name = name.trim().to_string();
        if is_basic_or_remote_display_adapter(&name) {
            continue;
        }
        let version = version.trim();
        let driver_version = if version.is_empty() {
            "Unknown".to_string()
        } else {
            version.to_string()
        };
        let (driver_date, age_days) = match date_secs {
            Some(secs) => {
                let display = crate::util::display_timestamp_for_secs(secs);
                let date = display.chars().take(10).collect::<String>();
                let difference = i128::from(now_unix_secs) - i128::from(secs);
                let days = if difference <= 0 {
                    0
                } else {
                    (difference / 86_400) as i64
                };
                (Some(date), Some(days))
            }
            None => (None, None),
        };
        let needs_attention = age_days.is_some_and(|days| days > 90);
        drivers.push(GpuDriverInfo {
            name,
            driver_version,
            driver_date,
            age_days,
            needs_attention,
        });
    }
    drivers
}

// ---------------------------------------------------------------------------
// Windows implementation: winget discovery, streaming processes, WMI
// ---------------------------------------------------------------------------

#[cfg(windows)]
mod windows_impl {
    use super::*;
    use std::io::Read;
    use std::os::windows::process::CommandExt;
    use std::process::{Child, Command, Stdio};
    use std::sync::atomic::Ordering;
    use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
    use std::thread;
    use std::time::{Duration, Instant};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const LIST_TIMEOUT: Duration = Duration::from_secs(5 * 60);
    const UPGRADE_TIMEOUT: Duration = Duration::from_secs(15 * 60);
    const MAX_CAPTURED_LINES: usize = 8000;
    const READER_GRACE: Duration = Duration::from_millis(1500);

    pub(super) fn find_winget() -> Option<PathBuf> {
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            candidates.push(
                PathBuf::from(local)
                    .join("Microsoft")
                    .join("WindowsApps")
                    .join("winget.exe"),
            );
        }
        if let Some(profile) = std::env::var_os("USERPROFILE") {
            candidates.push(
                PathBuf::from(profile)
                    .join("AppData")
                    .join("Local")
                    .join("Microsoft")
                    .join("WindowsApps")
                    .join("winget.exe"),
            );
        }
        if let Some(path) = std::env::var_os("PATH") {
            for directory in std::env::split_paths(&path) {
                candidates.push(directory.join("winget.exe"));
            }
        }
        if let Some(windows_dir) = std::env::var_os("SystemRoot") {
            candidates.push(
                PathBuf::from(windows_dir)
                    .join("System32")
                    .join("winget.exe"),
            );
        }
        for candidate in candidates {
            if candidate.exists() {
                return Some(candidate);
            }
        }

        // Fall back to `where.exe` for unusual PATH entries or execution
        // aliases that the existence checks above cannot see.
        let where_bundled = crate::winutil::system32_dir().join("where.exe");
        let where_exe = if where_bundled.is_file() {
            where_bundled
        } else {
            PathBuf::from("where.exe")
        };
        let output = Command::new(where_exe)
            .arg("winget")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let path = PathBuf::from(trimmed);
            if path.exists() {
                return Some(path);
            }
            if trimmed.eq_ignore_ascii_case("winget") || trimmed.eq_ignore_ascii_case("winget.exe")
            {
                return Some(PathBuf::from(trimmed));
            }
        }
        None
    }

    struct StreamResult {
        exit_code: Option<i32>,
        lines: Vec<String>,
        cancelled: bool,
        timed_out: bool,
        spawn_error: Option<String>,
    }

    fn emit_pending(pending: &mut Vec<u8>, tx: &Sender<String>) {
        if pending.is_empty() {
            return;
        }
        let raw = String::from_utf8_lossy(pending).into_owned();
        pending.clear();
        if let Some(line) = clean_stream_line(&raw) {
            let _ = tx.send(line);
        }
    }

    fn spawn_pipe_reader<R: Read + Send + 'static>(
        mut reader: R,
        tx: Sender<String>,
    ) -> thread::JoinHandle<()> {
        thread::spawn(move || {
            let mut buffer = [0u8; 4096];
            let mut pending: Vec<u8> = Vec::new();
            loop {
                match reader.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(count) => {
                        for &byte in &buffer[..count] {
                            match byte {
                                b'\n' | b'\r' => emit_pending(&mut pending, &tx),
                                8 => {
                                    pending.pop();
                                }
                                0 => {}
                                _ => {
                                    pending.push(byte);
                                    if pending.len() >= 8192 {
                                        emit_pending(&mut pending, &tx);
                                    }
                                }
                            }
                        }
                    }
                    Err(_) => break,
                }
            }
            emit_pending(&mut pending, &tx);
        })
    }

    fn kill_child_tree(child: &mut Child) {
        let pid = child.id().to_string();
        let bundled = crate::winutil::system32_dir().join("taskkill.exe");
        let taskkill = if bundled.is_file() {
            bundled
        } else {
            PathBuf::from("taskkill.exe")
        };
        let _ = Command::new(taskkill)
            .args(["/PID", pid.as_str(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .status();
        let _ = child.kill();
        let _ = child.wait();
    }

    fn capture_line(lines: &mut Vec<String>, line: String, on_output: &mut dyn FnMut(String)) {
        if lines.len() < MAX_CAPTURED_LINES {
            lines.push(line.clone());
        }
        on_output(line);
    }

    fn run_streaming_command(
        program: &std::path::Path,
        args: &[String],
        timeout: Duration,
        cancel: Option<&AtomicBool>,
        on_output: &mut dyn FnMut(String),
    ) -> StreamResult {
        let mut command = Command::new(program);
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW);
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(error) => {
                return StreamResult {
                    exit_code: None,
                    lines: Vec::new(),
                    cancelled: false,
                    timed_out: false,
                    spawn_error: Some(format!(
                        "Could not start winget ({}): {error}",
                        program.display()
                    )),
                };
            }
        };

        let (line_tx, line_rx): (Sender<String>, Receiver<String>) = mpsc::channel();
        let stdout_handle = child
            .stdout
            .take()
            .map(|pipe| spawn_pipe_reader(pipe, line_tx.clone()));
        let stderr_handle = child
            .stderr
            .take()
            .map(|pipe| spawn_pipe_reader(pipe, line_tx.clone()));
        drop(line_tx);

        let started = Instant::now();
        let mut lines: Vec<String> = Vec::new();
        let mut cancelled = false;
        let mut timed_out = false;
        let mut exit_status = None;
        let mut wait_error: Option<String> = None;

        loop {
            loop {
                match line_rx.try_recv() {
                    Ok(line) => capture_line(&mut lines, line, on_output),
                    Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => break,
                }
            }

            if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
                cancelled = true;
                kill_child_tree(&mut child);
                break;
            }
            if started.elapsed() >= timeout {
                timed_out = true;
                kill_child_tree(&mut child);
                break;
            }
            match child.try_wait() {
                Ok(Some(status)) => {
                    exit_status = Some(status);
                    break;
                }
                Ok(None) => thread::sleep(Duration::from_millis(50)),
                Err(error) => {
                    wait_error = Some(format!("Could not wait for winget: {error}"));
                    kill_child_tree(&mut child);
                    break;
                }
            }
        }

        // Drain final lines. Detach readers if a grandchild keeps a pipe open.
        let deadline = Instant::now() + READER_GRACE;
        loop {
            let mut disconnected = false;
            loop {
                match line_rx.try_recv() {
                    Ok(line) => capture_line(&mut lines, line, on_output),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
            if disconnected || Instant::now() >= deadline {
                break;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            match line_rx.recv_timeout(remaining.min(Duration::from_millis(50))) {
                Ok(line) => capture_line(&mut lines, line, on_output),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        // Reader threads finish on their own when the pipes close. Dropping
        // the handles detaches them so a lingering grandchild cannot hang us.
        drop(stdout_handle);
        drop(stderr_handle);

        let exit_code = if cancelled || timed_out || wait_error.is_some() {
            None
        } else {
            exit_status.and_then(|status| status.code())
        };
        StreamResult {
            exit_code,
            lines,
            cancelled,
            timed_out,
            spawn_error: wait_error,
        }
    }

    pub(super) fn list_upgrades() -> Result<Vec<UpgradeEntry>, String> {
        let program = find_winget().ok_or_else(winget_missing_message)?;
        let args = vec![
            "upgrade".to_string(),
            "--accept-source-agreements".to_string(),
            "--disable-interactivity".to_string(),
        ];
        let cancel = AtomicBool::new(false);
        let mut sink = |_line: String| {};
        let result = run_streaming_command(&program, &args, LIST_TIMEOUT, Some(&cancel), &mut sink);
        if let Some(error) = result.spawn_error {
            return Err(format!(
                "{error}. Check that winget is installed and working, then try again."
            ));
        }
        if result.timed_out {
            return Err(format!(
                "winget timed out after {} seconds while checking for updates. Check the network connection and try again.",
                LIST_TIMEOUT.as_secs()
            ));
        }
        let output = result.lines.join("\n");
        let entries = parse_upgrade_table(&output);
        if result.exit_code == Some(0) {
            return Ok(entries);
        }
        if entries.is_empty() && is_no_upgrade_output(&output) {
            return Ok(Vec::new());
        }
        match result.exit_code {
            Some(code) => Err(format!(
                "winget exited with {} while checking for updates.{}",
                format_exit_code(code),
                error_tail_suffix(&output)
            )),
            None => Err(format!(
                "winget did not report an exit code while checking for updates.{}",
                error_tail_suffix(&output)
            )),
        }
    }

    pub(super) fn upgrade_apps(
        ids: &[String],
        cancel: &AtomicBool,
        on_output: &mut dyn FnMut(String),
    ) -> UpdateOutcome {
        let ids = clean_ids(ids);
        if ids.is_empty() {
            return UpdateOutcome {
                error: Some("No apps selected to update.".to_string()),
                ..UpdateOutcome::default()
            };
        }
        let Some(program) = find_winget() else {
            return UpdateOutcome {
                error: Some(winget_missing_message()),
                ..UpdateOutcome::default()
            };
        };

        let mut outcome = UpdateOutcome::default();
        let mut last_exit_code: Option<i32> = None;
        let mut first_failure: Option<String> = None;

        for (index, id) in ids.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                outcome.cancelled = true;
                outcome.failed.extend(ids[index..].iter().cloned());
                on_output("Cancelled by user.".to_string());
                break;
            }

            on_output(format!("> Updating {id}"));
            let args = vec![
                "upgrade".to_string(),
                "--id".to_string(),
                id.clone(),
                "--silent".to_string(),
                "--accept-source-agreements".to_string(),
                "--accept-package-agreements".to_string(),
                "--disable-interactivity".to_string(),
            ];
            let result = run_streaming_command(
                &program,
                &args,
                UPGRADE_TIMEOUT,
                Some(cancel),
                &mut *on_output,
            );

            if let Some(error) = result.spawn_error {
                outcome.failed.push(id.clone());
                outcome.failed.extend(ids[index + 1..].iter().cloned());
                on_output(format!("Could not complete update for {id}: {error}"));
                first_failure.get_or_insert(format!("{id}: {error}"));
                break;
            }
            if result.cancelled {
                outcome.cancelled = true;
                outcome.failed.extend(ids[index..].iter().cloned());
                on_output(format!("Cancelled while updating {id}."));
                break;
            }
            if result.timed_out {
                outcome.failed.push(id.clone());
                let message = format!(
                    "Timed out after {} minutes while updating {id}. winget was stopped; the app may still be open or waiting for a prompt.",
                    UPGRADE_TIMEOUT.as_secs() / 60
                );
                on_output(message.clone());
                first_failure.get_or_insert(message);
                continue;
            }

            if let Some(code) = result.exit_code {
                last_exit_code = Some(code);
            }
            if result.exit_code == Some(0) {
                outcome.updated.push(id.clone());
                on_output(format!("Finished updating {id}."));
                continue;
            }

            outcome.failed.push(id.clone());
            let code_text = result
                .exit_code
                .map(format_exit_code)
                .unwrap_or_else(|| "an unknown exit code".to_string());
            let hint = failure_hint(&result.lines);
            let message = format!("Failed to update {id}: winget exited with {code_text}. {hint}");
            on_output(message.clone());
            first_failure.get_or_insert(message);
        }

        outcome.exit_code = last_exit_code;
        outcome.success = !outcome.cancelled
            && outcome.failed.is_empty()
            && outcome.updated.len() == ids.len();

        if outcome.cancelled {
            outcome.error = Some(if outcome.updated.is_empty() {
                "Update cancelled by user.".to_string()
            } else {
                format!(
                    "Update cancelled by user after updating {}. Remaining apps were not updated.",
                    outcome.updated.len()
                )
            });
        } else if !outcome.failed.is_empty() {
            let detail = first_failure
                .unwrap_or_else(|| "Check the output above for details.".to_string());
            outcome.error = Some(if outcome.updated.is_empty() {
                format!("No apps were updated. {detail}")
            } else {
                format!(
                    "Updated {} of {} apps. Failed: {}. {detail}",
                    outcome.updated.len(),
                    ids.len(),
                    outcome.failed.join(", ")
                )
            });
        } else if outcome.updated.len() != ids.len() {
            outcome.error = Some("No apps were updated.".to_string());
        }

        outcome
    }

    pub(super) fn scan_gpu_drivers() -> Result<Vec<GpuDriverInfo>, String> {
        let _com = crate::wmiutil::init_com().ok_or_else(|| {
            "Could not start Windows Management Instrumentation.".to_string()
        })?;
        let services = crate::wmiutil::connect_wmi("ROOT\\CIMV2").ok_or_else(|| {
            "Could not connect to Windows Management Instrumentation.".to_string()
        })?;
        let objects = crate::wmiutil::query_objects(
            &services,
            "SELECT Name, DriverVersion, DriverDate FROM Win32_VideoController",
            64,
            crate::wmiutil::QUERY_TIMEOUT,
        )?;
        let mut raw = Vec::new();
        for object in &objects {
            let name = crate::wmiutil::text(object, "Name").unwrap_or_default();
            let version = crate::wmiutil::text(object, "DriverVersion").unwrap_or_default();
            let date = crate::wmiutil::timestamp_secs(object, "DriverDate").or_else(|| {
                crate::wmiutil::text(object, "DriverDate")
                    .and_then(|text| parse_gpu_driver_date_secs(&text))
            });
            raw.push((name, version, date));
        }
        Ok(evaluate_gpu_drivers(raw, crate::util::now_unix_secs()))
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn table_header(name: &str, id: &str, version: &str, available: &str, source: &str) -> String {
        format!(
            "{name:<36} {id:<28} {version:<12} {available:<12} {source}"
        )
    }

    fn table_row(name: &str, id: &str, version: &str, available: &str, source: &str) -> String {
        format!(
            "{name:<36} {id:<28} {version:<12} {available:<12} {source}"
        )
    }

    #[test]
    fn parses_realistic_winget_upgrade_table() {
        let mut output = String::new();
        output.push_str("Name                                 Id                           Version      Available    Source\n");
        output.push_str("----------------------------------------------------------------------------------------------------\n");
        output.push_str(&table_row(
            "7-Zip",
            "7zip.7zip",
            "23.01",
            "24.09",
            "winget",
        ));
        output.push('\n');
        output.push_str(&table_row(
            "Microsoft Visual Studio Code (User)",
            "Microsoft.VisualStudioCode",
            "1.84.2",
            "1.85.1",
            "winget",
        ));
        output.push('\n');
        output.push_str(&table_row(
            "Mozilla Firefox",
            "Mozilla.Firefox",
            "121.0",
            "122.0",
            "winget",
        ));
        output.push('\n');
        output.push_str("3 upgrades available.\n");

        let entries = parse_upgrade_table(&output);
        assert_eq!(entries.len(), 3);
        assert_eq!(
            entries[0],
            UpgradeEntry {
                name: "7-Zip".into(),
                id: "7zip.7zip".into(),
                current: "23.01".into(),
                available: "24.09".into(),
                source: "winget".into(),
            }
        );
        assert_eq!(entries[1].name, "Microsoft Visual Studio Code (User)");
        assert_eq!(entries[1].id, "Microsoft.VisualStudioCode");
        assert_eq!(entries[1].current, "1.84.2");
        assert_eq!(entries[1].available, "1.85.1");
        assert_eq!(entries[2].name, "Mozilla Firefox");
        assert_eq!(entries[2].source, "winget");
    }

    #[test]
    fn parses_app_name_header_without_source_column() {
        let header = format!(
            "{:<28} {:<28} {:<12} {:<12}",
            "App Name", "Id", "Version", "Available"
        );
        let row_one = format!(
            "{:<28} {:<28} {:<12} {:<12}",
            "Contoso Game Launcher", "Contoso.GameLauncher", "1.0.0", "2.0.0"
        );
        let row_two = format!(
            "{:<28} {:<28} {:<12} {:<12}",
            "Fabrikam Notes", "Fabrikam.Notes", "3.1", "3.2"
        );
        let output = format!(
            "{header}\n{}\n{row_one}\n{row_two}\n",
            "-".repeat(84)
        );

        let entries = parse_upgrade_table(&output);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].name, "Contoso Game Launcher");
        assert_eq!(entries[0].id, "Contoso.GameLauncher");
        assert_eq!(entries[0].current, "1.0.0");
        assert_eq!(entries[0].available, "2.0.0");
        assert_eq!(entries[0].source, "");
        assert_eq!(entries[1].name, "Fabrikam Notes");
    }

    #[test]
    fn ignores_ansi_spinner_noise_and_footer() {
        let header = format!(
            "\u{1b}[1;33m{}\u{1b}[0m",
            table_header("Name", "Id", "Version", "Available", "Source")
        );
        let output = format!(
            "\u{1b}[?25lFound existing package 7-Zip\r\n  - \r\\ \r| \r/ \r\nWarning: some noise line\r\n\r\n{header}\r\n{}\r\n{}\r\n{}\r\n{}\r\nDone.\r\n",
            "-".repeat(105),
            table_row("PowerShell 7-x64", "Microsoft.PowerShell", "7.3.9.0", "7.4.1.0", "winget"),
            table_row("Git", "Git.Git", "2.43.0", "2.44.0", "winget"),
            "2 upgrades available."
        );

        let entries = parse_upgrade_table(&output);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].name, "PowerShell 7-x64");
        assert_eq!(entries[0].id, "Microsoft.PowerShell");
        assert_eq!(entries[1].name, "Git");
        assert_eq!(entries[1].available, "2.44.0");
    }

    #[test]
    fn stream_filter_preserves_separator_for_table_parsing() {
        let header = format!(
            "\u{1b}[1;33m{}\u{1b}[0m",
            table_header("Name", "Id", "Version", "Available", "Source")
        );
        let raw_lines = [
            "  - ".to_string(),
            "\\".to_string(),
            "|".to_string(),
            "/".to_string(),
            header,
            "-".repeat(105),
            table_row(
                "PowerShell 7-x64",
                "Microsoft.PowerShell",
                "7.3.9.0",
                "7.4.1.0",
                "winget",
            ),
            table_row("Git", "Git.Git", "2.43.0", "2.44.0", "winget"),
            "2 upgrades available.".to_string(),
        ];
        let filtered: Vec<String> = raw_lines
            .iter()
            .filter_map(|raw| clean_stream_line(raw))
            .collect();
        assert!(filtered.iter().any(|line| line.starts_with("----")));
        let entries = parse_upgrade_table(&filtered.join("\n"));
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].id, "Microsoft.PowerShell");
        assert_eq!(entries[1].id, "Git.Git");
    }

    #[test]
    fn empty_and_no_update_outputs_return_no_entries() {
        assert!(parse_upgrade_table("").is_empty());
        assert!(parse_upgrade_table("No installed package found matching input criteria.\n").is_empty());
        assert!(parse_upgrade_table("No applicable update found.\n").is_empty());
        let header = table_header("Name", "Id", "Version", "Available", "Source");
        let output = format!("{header}\n{}\n", "-".repeat(105));
        assert!(parse_upgrade_table(&output).is_empty());
        assert!(is_no_upgrade_output("No applicable update found."));
        assert!(is_no_upgrade_output(
            "No installed package found matching input criteria."
        ));
        assert!(!is_no_upgrade_output("Failed when searching source"));
    }

    #[test]
    fn skips_malformed_rows_and_handles_missing_rows() {
        let header = table_header("Name", "Id", "Version", "Available", "Source");
        // A footer that happens to start before the Available column must not
        // become an entry.
        let footer = "The following packages have an update available.";
        let output = format!(
            "{header}\n{}\n{}\n{}\n",
            "-".repeat(105),
            table_row("Good App", "Good.App", "1.0", "1.1", "winget"),
            footer
        );
        let entries = parse_upgrade_table(&output);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].id, "Good.App");

        // Fake header without a separator is ignored.
        let bogus = "Name Id Version Available Source\nSome App Some.Id 1.0 2.0 winget\n";
        assert!(parse_upgrade_table(bogus).is_empty());
    }

    #[test]
    fn strips_ansi_escape_sequences() {
        assert_eq!(strip_ansi("\u{1b}[31mred\u{1b}[0m plain"), "red plain");
        assert_eq!(strip_ansi("\u{1b}]0;title\u{7}text"), "text");
        assert_eq!(strip_ansi("plain"), "plain");
    }

    #[test]
    fn formats_exit_codes_and_cleans_ids() {
        assert_eq!(format_exit_code(0), "exit code 0");
        assert_eq!(format_exit_code(5), "exit code 5");
        assert_eq!(format_exit_code(-1), "exit code -1 (0xFFFFFFFF)");
        let ids = vec![
            "  Git.Git ".to_string(),
            "Git.Git".to_string(),
            "".to_string(),
            "Mozilla.Firefox".to_string(),
        ];
        assert_eq!(
            clean_ids(&ids),
            vec!["Git.Git".to_string(), "Mozilla.Firefox".to_string()]
        );
    }

    #[test]
    fn failure_hints_cover_locked_apps_and_admin_prompts() {
        let locked = vec![
            "Installer failed: application is being used by another process (0x80073D02)"
                .to_string(),
        ];
        assert!(failure_hint(&locked).contains("in use"));

        let admin = vec![
            "The installer requires administrator privileges. Access denied (0x80070005)"
                .to_string(),
        ];
        assert!(failure_hint(&admin).contains("Administrator"));

        let source = vec!["Failed when searching source; unable to connect".to_string()];
        assert!(failure_hint(&source).contains("package source"));

        let generic = vec!["Unexpected failure".to_string()];
        assert!(failure_hint(&generic).contains("temporary error"));
    }

    #[test]
    fn output_tail_keeps_only_the_last_lines() {
        let output = "line1\nline2\nline3\nline4\n";
        assert_eq!(output_tail(output, 2), "line3\nline4");
        assert_eq!(output_tail("   \n\n", 4), "");
        assert_eq!(error_tail_suffix(""), "");
        assert!(error_tail_suffix("boom").contains("Last winget output:\nboom"));
    }

    #[test]
    fn parses_gpu_driver_dates_in_common_wmi_forms() {
        let expected = crate::util::parse_iso_utc_secs("2024-01-15T00:00:00Z").unwrap();
        assert_eq!(parse_gpu_driver_date_secs("20240115"), Some(expected));
        assert_eq!(parse_gpu_driver_date_secs("2024-01-15"), Some(expected));
        assert_eq!(
            parse_gpu_driver_date_secs("20240115000000.000000-000"),
            Some(expected)
        );
        assert_eq!(
            parse_gpu_driver_date_secs("\"2024-01-15T00:00:00Z\""),
            Some(expected)
        );
        assert_eq!(parse_gpu_driver_date_secs("20240230"), None);
        assert_eq!(parse_gpu_driver_date_secs("not a date"), None);
        assert_eq!(parse_gpu_driver_date_secs(""), None);
    }

    #[test]
    fn gpu_driver_evaluation_flags_drivers_older_than_90_days() {
        let now = crate::util::parse_iso_utc_secs("2026-12-23T00:00:00Z").unwrap();
        let ninety_days = parse_gpu_driver_date_secs("2026-09-24").unwrap();
        let ninety_one_days = parse_gpu_driver_date_secs("2026-09-23").unwrap();
        let raw = vec![
            (
                "NVIDIA GeForce RTX 4070".to_string(),
                "560.94".to_string(),
                Some(ninety_one_days),
            ),
            (
                "AMD Radeon RX 7800 XT".to_string(),
                "24.10.1".to_string(),
                Some(ninety_days),
            ),
            (
                "Microsoft Basic Display Adapter".to_string(),
                "10.0.22621.1".to_string(),
                Some(ninety_one_days),
            ),
            (
                "Intel(R) Arc(TM) A770 Graphics".to_string(),
                "".to_string(),
                None,
            ),
        ];
        let drivers = evaluate_gpu_drivers(raw, now);
        assert_eq!(drivers.len(), 3);
        assert_eq!(drivers[0].name, "NVIDIA GeForce RTX 4070");
        assert_eq!(drivers[0].driver_date.as_deref(), Some("2026-09-23"));
        assert_eq!(drivers[0].age_days, Some(91));
        assert!(drivers[0].needs_attention);

        assert_eq!(drivers[1].driver_date.as_deref(), Some("2026-09-24"));
        assert_eq!(drivers[1].age_days, Some(90));
        assert!(!drivers[1].needs_attention);

        assert_eq!(drivers[2].driver_version, "Unknown");
        assert_eq!(drivers[2].driver_date, None);
        assert_eq!(drivers[2].age_days, None);
        assert!(!drivers[2].needs_attention);
    }
}
