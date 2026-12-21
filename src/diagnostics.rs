//! System repair and diagnostic tasks with live, streamed output.
//!
//! DISM and SFC run as child processes with redirected stdout/stderr. A
//! background worker (spawned by the UI) calls [`run`]; output lines and status
//! messages stream through an `mpsc` channel, so the interface never blocks.
//! dxdiag export, dxdiag launch, and Windows Memory Diagnostic use the same
//! event channel.

use std::collections::VecDeque;
use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use crate::util::{file_timestamp_now, format_bytes};
use crate::winutil;

/// Prevents console windows from flashing when Ferrite spawns console tools.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Every diagnostic action Ferrite can start.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DiagnosticKind {
    DismCheckHealth,
    DismRestoreHealth,
    SfcScannow,
    DxDiagExport,
    DxDiagLaunch,
    MemoryDiagnostic,
}

impl DiagnosticKind {
    pub const ALL: [DiagnosticKind; 6] = [
        DiagnosticKind::DismCheckHealth,
        DiagnosticKind::DismRestoreHealth,
        DiagnosticKind::SfcScannow,
        DiagnosticKind::DxDiagExport,
        DiagnosticKind::DxDiagLaunch,
        DiagnosticKind::MemoryDiagnostic,
    ];

    /// Identifier used with `--task=<id>` when relaunching elevated.
    pub fn cli_id(self) -> &'static str {
        match self {
            DiagnosticKind::DismCheckHealth => "dism-check",
            DiagnosticKind::DismRestoreHealth => "dism-restore",
            DiagnosticKind::SfcScannow => "sfc",
            DiagnosticKind::DxDiagExport => "dxdiag-export",
            DiagnosticKind::DxDiagLaunch => "dxdiag-launch",
            DiagnosticKind::MemoryDiagnostic => "mdsched",
        }
    }

    pub fn from_cli_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.cli_id() == id)
    }

    pub fn title(self) -> &'static str {
        match self {
            DiagnosticKind::DismCheckHealth => "DISM CheckHealth",
            DiagnosticKind::DismRestoreHealth => "DISM RestoreHealth",
            DiagnosticKind::SfcScannow => "System File Checker (SFC)",
            DiagnosticKind::DxDiagExport => "DirectX Diagnostic Report",
            DiagnosticKind::DxDiagLaunch => "DirectX Diagnostic Tool",
            DiagnosticKind::MemoryDiagnostic => "Windows Memory Diagnostic",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            DiagnosticKind::DismCheckHealth => {
                "Quickly checks the Windows component store for corruption. This does not repair anything."
            }
            DiagnosticKind::DismRestoreHealth => {
                "Scans the component store and repairs damaged system components. It may download replacement files from Windows Update."
            }
            DiagnosticKind::SfcScannow => {
                "Scans protected Windows system files and replaces damaged versions with cached copies."
            }
            DiagnosticKind::DxDiagExport => {
                "Runs DirectX Diagnostic Tool and writes a full system report to Ferrite's reports folder."
            }
            DiagnosticKind::DxDiagLaunch => {
                "Opens the DirectX Diagnostic Tool so you can inspect devices and save a report manually."
            }
            DiagnosticKind::MemoryDiagnostic => {
                "Opens Windows Memory Diagnostic. Choose Restart now to test your RAM; Windows runs the test before starting again."
            }
        }
    }

    /// Equivalent command line, shown on the task card.
    pub fn command_preview(self) -> &'static str {
        match self {
            DiagnosticKind::DismCheckHealth => {
                "DISM.exe /Online /Cleanup-Image /CheckHealth"
            }
            DiagnosticKind::DismRestoreHealth => {
                "DISM.exe /Online /Cleanup-Image /RestoreHealth"
            }
            DiagnosticKind::SfcScannow => "sfc.exe /scannow",
            DiagnosticKind::DxDiagExport => "dxdiag.exe /t <report file>",
            DiagnosticKind::DxDiagLaunch => "dxdiag.exe",
            DiagnosticKind::MemoryDiagnostic => "mdsched.exe",
        }
    }

    pub fn estimate(self) -> &'static str {
        match self {
            DiagnosticKind::DismCheckHealth => "About 1 minute",
            DiagnosticKind::DismRestoreHealth => "5–20 minutes",
            DiagnosticKind::SfcScannow => "5–15 minutes",
            DiagnosticKind::DxDiagExport => "Under 1 minute",
            DiagnosticKind::DxDiagLaunch => "Opens immediately",
            DiagnosticKind::MemoryDiagnostic => "Restarts Windows",
        }
    }

    /// True when the process running the command must already be elevated.
    /// (Memory Diagnostic asks for elevation by itself through UAC.)
    pub fn requires_admin(self) -> bool {
        matches!(
            self,
            DiagnosticKind::DismCheckHealth
                | DiagnosticKind::DismRestoreHealth
                | DiagnosticKind::SfcScannow
        )
    }

    /// True when Ferrite can stop the underlying process.
    pub fn supports_cancel(self) -> bool {
        matches!(
            self,
            DiagnosticKind::DismCheckHealth
                | DiagnosticKind::DismRestoreHealth
                | DiagnosticKind::SfcScannow
                | DiagnosticKind::DxDiagExport
        )
    }
}

/// Parse `--task=<id>` or `--task <id>` from command-line arguments.
pub fn parse_cli_task<I, S>(args: I) -> Option<DiagnosticKind>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let mut args = args.into_iter();
    while let Some(argument) = args.next() {
        let text = argument.as_ref().to_string_lossy();
        if let Some(id) = text.strip_prefix("--task=") {
            if let Some(kind) = DiagnosticKind::from_cli_id(id) {
                return Some(kind);
            }
        } else if text == "--task" {
            if let Some(value) = args.next() {
                if let Some(kind) = DiagnosticKind::from_cli_id(value.as_ref().to_string_lossy().as_ref()) {
                    return Some(kind);
                }
            }
        }
    }
    None
}

/// Messages streamed from a running diagnostic task to the UI.
#[derive(Debug)]
pub enum DiagEvent {
    /// A short progress message that is not command output.
    Status(String),
    /// One line of command output (stdout or stderr).
    Output(String),
    /// A partial output line that redraws the previous line in place. System
    /// tools use a carriage return (`\r`) for live progress updates.
    OutputUpdate(String),
    /// The task reached a final state. Sent exactly once.
    Finished(DiagOutcome),
}

/// Final result of a diagnostic task.
#[derive(Clone, Debug)]
pub struct DiagOutcome {
    pub kind: DiagnosticKind,
    /// True when the tool ran to completion without a fatal exit code.
    pub success: bool,
    pub cancelled: bool,
    /// True when the tool finished but reported something worth attention.
    pub attention: bool,
    pub exit_code: Option<i32>,
    pub summary: String,
    /// Set for dxdiag exports.
    pub report_path: Option<PathBuf>,
}

impl DiagOutcome {
    fn basic(kind: DiagnosticKind) -> Self {
        Self {
            kind,
            success: false,
            cancelled: false,
            attention: false,
            exit_code: None,
            summary: String::new(),
            report_path: None,
        }
    }

    fn failure(kind: DiagnosticKind, message: impl Into<String>) -> Self {
        Self {
            success: false,
            summary: message.into(),
            ..Self::basic(kind)
        }
    }

    fn success(kind: DiagnosticKind, summary: impl Into<String>) -> Self {
        Self {
            success: true,
            summary: summary.into(),
            ..Self::basic(kind)
        }
    }
}

/// Run a diagnostic task on the calling thread and stream events through `tx`.
///
/// The UI starts this inside a background worker thread. `cancel` can be set
/// from another thread to stop DISM, SFC, or a dxdiag export.
pub fn run(kind: DiagnosticKind, tx: &Sender<DiagEvent>, cancel: &AtomicBool) {
    let outcome = match kind {
        DiagnosticKind::DismCheckHealth => run_dism(false, tx, cancel),
        DiagnosticKind::DismRestoreHealth => run_dism(true, tx, cancel),
        DiagnosticKind::SfcScannow => run_sfc(tx, cancel),
        DiagnosticKind::DxDiagExport => run_dxdiag_export(tx, cancel),
        DiagnosticKind::DxDiagLaunch => launch_dxdiag(tx),
        DiagnosticKind::MemoryDiagnostic => launch_mdsched(tx),
    };
    let _ = tx.send(DiagEvent::Finished(outcome));
}

fn send_status(tx: &Sender<DiagEvent>, message: impl Into<String>) {
    let _ = tx.send(DiagEvent::Status(message.into()));
}

fn run_dism(restore: bool, tx: &Sender<DiagEvent>, cancel: &AtomicBool) -> DiagOutcome {
    let kind = if restore {
        DiagnosticKind::DismRestoreHealth
    } else {
        DiagnosticKind::DismCheckHealth
    };
    if restore {
        send_status(
            tx,
            "Starting DISM RestoreHealth. This can take 5–20 minutes; keep the window open.",
        );
    } else {
        send_status(tx, "Starting DISM CheckHealth…");
    }
    let program = winutil::system32_dir().join("Dism.exe");
    let args: Vec<OsString> = [
        "/Online",
        "/Cleanup-Image",
        if restore { "/RestoreHealth" } else { "/CheckHealth" },
    ]
    .iter()
    .map(OsString::from)
    .collect();
    run_streaming(kind, &program, &args, tx, cancel, None)
}

fn run_sfc(tx: &Sender<DiagEvent>, cancel: &AtomicBool) -> DiagOutcome {
    send_status(
        tx,
        "Starting System File Checker. This can take 5–15 minutes; keep the window open.",
    );
    let program = winutil::system32_dir().join("sfc.exe");
    let args = [OsString::from("/scannow")];
    run_streaming(
        DiagnosticKind::SfcScannow,
        &program,
        &args,
        tx,
        cancel,
        None,
    )
}

fn run_dxdiag_export(tx: &Sender<DiagEvent>, cancel: &AtomicBool) -> DiagOutcome {
    let kind = DiagnosticKind::DxDiagExport;
    send_status(tx, "Starting DirectX Diagnostic Tool report export…");

    let reports = match winutil::reports_dir() {
        Ok(dir) => dir,
        Err(message) => return DiagOutcome::failure(kind, message),
    };
    let report_path = reports.join(format!("DxDiag-{}.txt", file_timestamp_now()));
    let program = winutil::system32_dir().join("dxdiag.exe");
    if !program.is_file() {
        return DiagOutcome::failure(
            kind,
            format!("Could not find dxdiag.exe at {}.", program.display()),
        );
    }

    let args = vec![
        OsString::from("/t"),
        report_path.as_os_str().to_os_string(),
    ];
    let mut outcome = run_streaming(kind, &program, &args, tx, cancel, Some(Duration::from_secs(180)));

    // Cancellation, timeout, or a failure to start: keep that outcome.
    if outcome.cancelled || outcome.exit_code.is_none() {
        return outcome;
    }
    if !outcome.success {
        return outcome;
    }

    match std::fs::metadata(&report_path) {
        Ok(meta) if meta.len() > 0 => {
            outcome.attention = false;
            outcome.summary = format!(
                "Report exported ({}). Open it below, or find it in Ferrite's reports folder.",
                format_bytes(meta.len())
            );
            outcome.report_path = Some(report_path);
        }
        _ => {
            outcome.success = false;
            outcome.attention = false;
            outcome.summary = "dxdiag closed without writing a report. Try Launch dxdiag, then use Save All Information… instead.".to_string();
        }
    }
    outcome
}

fn launch_dxdiag(tx: &Sender<DiagEvent>) -> DiagOutcome {
    let kind = DiagnosticKind::DxDiagLaunch;
    send_status(tx, "Opening DirectX Diagnostic Tool…");
    let program = winutil::system32_dir().join("dxdiag.exe");
    if !program.is_file() {
        return DiagOutcome::failure(
            kind,
            format!("Could not find dxdiag.exe at {}.", program.display()),
        );
    }
    match winutil::shell_execute("open", &program.to_string_lossy(), None, None) {
        Ok(()) => DiagOutcome::success(
            kind,
            "DirectX Diagnostic Tool opened. Use Save All Information… in dxdiag to export a report manually.",
        ),
        Err(message) => DiagOutcome::failure(kind, message),
    }
}

fn launch_mdsched(tx: &Sender<DiagEvent>) -> DiagOutcome {
    let kind = DiagnosticKind::MemoryDiagnostic;
    send_status(
        tx,
        "Opening Windows Memory Diagnostic. Windows may ask for administrator permission…",
    );
    let program = winutil::system32_dir().join("mdsched.exe");
    if !program.is_file() {
        return DiagOutcome::failure(
            kind,
            format!("Could not find mdsched.exe at {}.", program.display()),
        );
    }
    // "runas" elevates the tool through UAC. If UAC is declined, the error is
    // reported cleanly in the UI. Once open, the user chooses when to restart.
    match winutil::shell_execute("runas", &program.to_string_lossy(), None, None) {
        Ok(()) => DiagOutcome::success(
            kind,
            "Windows Memory Diagnostic is open. Choose Restart now to test your memory. Save your work first: Windows restarts to run the test outside Windows.",
        ),
        Err(message) => DiagOutcome::failure(kind, message),
    }
}

/// One piece of decoded console output. `overwrite` is true when a carriage
/// return (`\r`) asks the console to redraw the current line in place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ConsoleLine {
    pub(crate) text: String,
    pub(crate) overwrite: bool,
}

pub(crate) fn spawn_console_reader<R: Read + Send + 'static>(
    reader: Option<R>,
    line_tx: Sender<ConsoleLine>,
    done_tx: Sender<()>,
) {
    thread::spawn(move || {
        if let Some(reader) = reader {
            let mut decoder = ConsoleDecoder::new(reader);
            while !decoder.finished() {
                for line in decoder.read_lines() {
                    if line_tx.send(line).is_err() {
                        return;
                    }
                }
            }
        }
        let _ = done_tx.send(());
    });
}

fn forward_lines(
    line_rx: &Receiver<ConsoleLine>,
    tx: &Sender<DiagEvent>,
    recent: &mut VecDeque<String>,
) {
    while let Ok(line) = line_rx.try_recv() {
        if line.overwrite {
            if let Some(last) = recent.back_mut() {
                *last = line.text.clone();
            } else {
                recent.push_back(line.text.clone());
            }
            let _ = tx.send(DiagEvent::OutputUpdate(line.text));
        } else {
            if recent.len() >= 160 {
                recent.pop_front();
            }
            recent.push_back(line.text.clone());
            let _ = tx.send(DiagEvent::Output(line.text));
        }
    }
}

pub(crate) fn terminate_process_tree(child: &mut Child) {
    let pid = child.id();
    let pid_text = pid.to_string();
    let mut taskkill = Command::new(winutil::system32_dir().join("taskkill.exe"));
    taskkill
        .args(["/PID", pid_text.as_str(), "/T", "/F"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
    let _ = taskkill.status();
    let _ = child.kill();
    let _ = child.wait();
}

fn run_streaming(
    kind: DiagnosticKind,
    program: &Path,
    args: &[OsString],
    tx: &Sender<DiagEvent>,
    cancel: &AtomicBool,
    timeout: Option<Duration>,
) -> DiagOutcome {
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
            return DiagOutcome::failure(
                kind,
                format!("Could not start {}: {error}", program.display()),
            );
        }
    };

    let (line_tx, line_rx) = mpsc::channel::<ConsoleLine>();
    let (done_tx, done_rx) = mpsc::channel::<()>();
    spawn_console_reader(child.stdout.take(), line_tx.clone(), done_tx.clone());
    spawn_console_reader(child.stderr.take(), line_tx.clone(), done_tx.clone());
    drop(line_tx);
    drop(done_tx);

    let started = Instant::now();
    let mut recent: VecDeque<String> = VecDeque::new();
    let mut cancelled = false;
    let mut timed_out = false;
    let mut exit_status: Option<std::process::ExitStatus> = None;

    loop {
        forward_lines(&line_rx, tx, &mut recent);

        if cancel.load(Ordering::Relaxed) {
            cancelled = true;
            terminate_process_tree(&mut child);
            break;
        }

        match child.try_wait() {
            Ok(Some(status)) => {
                exit_status = Some(status);
                break;
            }
            Ok(None) => {
                if let Some(limit) = timeout {
                    if started.elapsed() >= limit {
                        timed_out = true;
                        terminate_process_tree(&mut child);
                        break;
                    }
                }
                thread::sleep(Duration::from_millis(60));
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return DiagOutcome::failure(
                    kind,
                    format!("Failed while waiting for {}: {error}", program.display()),
                );
            }
        }
    }

    // Give both pipe readers a short grace period to deliver the final lines.
    // If a descendant kept a pipe open, detach the reader instead of hanging.
    let deadline = Instant::now() + Duration::from_millis(1_200);
    let mut readers_done = 0usize;
    while readers_done < 2 {
        forward_lines(&line_rx, tx, &mut recent);
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        let wait = (deadline - now).min(Duration::from_millis(100));
        match done_rx.recv_timeout(wait) {
            Ok(()) => readers_done += 1,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    forward_lines(&line_rx, tx, &mut recent);

    if cancelled {
        return DiagOutcome {
            cancelled: true,
            summary: "Cancelled by user.".to_string(),
            ..DiagOutcome::basic(kind)
        };
    }
    if timed_out {
        let seconds = timeout.map(|limit| limit.as_secs()).unwrap_or_default();
        return DiagOutcome::failure(
            kind,
            format!("Timed out after {seconds} seconds and was stopped."),
        );
    }

    match exit_status {
        Some(status) => summarize_exit(kind, status.code(), &recent),
        None => DiagOutcome::failure(kind, "The command ended without an exit status."),
    }
}

fn summarize_exit(
    kind: DiagnosticKind,
    exit_code: Option<i32>,
    recent: &VecDeque<String>,
) -> DiagOutcome {
    let mut outcome = DiagOutcome {
        exit_code,
        ..DiagOutcome::basic(kind)
    };
    let Some(code) = exit_code else {
        outcome.summary = "The command ended without an exit code.".to_string();
        return outcome;
    };

    if code == 740 {
        outcome.summary =
            "Administrator privileges are required. Restart Ferrite as administrator and try again."
                .to_string();
        return outcome;
    }
    if code == 3010 {
        outcome.success = true;
        outcome.summary =
            "Completed successfully. Restart Windows to finish applying changes.".to_string();
        return outcome;
    }

    if code != 0 {
        outcome.summary = format!(
            "Command exited with code {code}. Read the output below for details."
        );
        return outcome;
    }

    outcome.success = true;
    let text = recent
        .iter()
        .rev()
        .take(100)
        .cloned()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();

    outcome.summary = match kind {
        DiagnosticKind::DismCheckHealth => {
            if text.contains("no component store corruption detected") {
                "No component store corruption detected.".to_string()
            } else if text.contains("component store is repairable") {
                outcome.attention = true;
                "The component store is repairable. Run DISM RestoreHealth, then SFC /scannow."
                    .to_string()
            } else if text.contains("component store is corrupted") {
                outcome.attention = true;
                "Component store corruption detected. Run DISM RestoreHealth to repair it."
                    .to_string()
            } else {
                "Health check completed. Read the output below for the component store status."
                    .to_string()
            }
        }
        DiagnosticKind::DismRestoreHealth => {
            if text.contains("operation completed successfully") {
                "Component store repair completed successfully.".to_string()
            } else {
                "DISM RestoreHealth finished. Read the output below for details.".to_string()
            }
        }
        DiagnosticKind::SfcScannow => {
            if text.contains("did not find any integrity violations") {
                "No integrity violations found.".to_string()
            } else if text.contains("successfully repaired them") {
                "Corrupt files were found and repaired.".to_string()
            } else if text.contains("unable to fix") {
                outcome.attention = true;
                "SFC found corrupt files but could not repair all of them. Read the output and check the CBS log.".to_string()
            } else {
                "System File Checker finished. Read the output below for the integrity result."
                    .to_string()
            }
        }
        _ => "Completed successfully.".to_string(),
    };
    outcome
}

// ---------------------------------------------------------------------------
// Console output decoding
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TextEncoding {
    Utf16Le,
    Utf16Be,
    Utf8OrOem,
}

/// Incremental decoder for child-process output. Windows system tools emit a
/// mix of UTF-16LE (DISM, SFC on many builds), UTF-8, and OEM code pages
/// (localized output). This decoder detects the encoding from the first bytes
/// and splits decoded text into lines without blocking.
struct ConsoleDecoder<R: Read> {
    inner: R,
    encoding: Option<TextEncoding>,
    raw: Vec<u8>,
    text: String,
    finished: bool,
    /// True while the current line was last drawn with a carriage-return
    /// overwrite, so the next line break finalizes it instead of adding a line.
    line_overwritten: bool,
}

impl<R: Read> ConsoleDecoder<R> {
    fn new(inner: R) -> Self {
        Self {
            inner,
            encoding: None,
            raw: Vec::new(),
            text: String::new(),
            finished: false,
            line_overwritten: false,
        }
    }

    fn finished(&self) -> bool {
        self.finished
    }

    fn detect_encoding(probe: &[u8]) -> (TextEncoding, usize) {
        if probe.starts_with(&[0xEF, 0xBB, 0xBF]) {
            return (TextEncoding::Utf8OrOem, 3);
        }
        if probe.starts_with(&[0xFF, 0xFE]) {
            return (TextEncoding::Utf16Le, 2);
        }
        if probe.starts_with(&[0xFE, 0xFF]) {
            return (TextEncoding::Utf16Be, 2);
        }
        let zero_count = probe.iter().filter(|&&byte| byte == 0).count();
        if probe.len() >= 4 && zero_count * 4 >= probe.len() {
            let even_zeros = probe.iter().step_by(2).filter(|&&byte| byte == 0).count();
            let odd_zeros = probe
                .iter()
                .skip(1)
                .step_by(2)
                .filter(|&&byte| byte == 0)
                .count();
            if odd_zeros >= even_zeros {
                return (TextEncoding::Utf16Le, 0);
            }
            return (TextEncoding::Utf16Be, 0);
        }
        (TextEncoding::Utf8OrOem, 0)
    }

    fn read_lines(&mut self) -> Vec<ConsoleLine> {
        if self.finished {
            return Vec::new();
        }
        let mut chunk = [0u8; 8192];
        match self.inner.read(&mut chunk) {
            Ok(0) => {
                self.finished = true;
                self.flush_all();
            }
            Ok(count) => {
                self.raw.extend_from_slice(&chunk[..count]);
                if self.encoding.is_none() {
                    let has_bom = self.raw.starts_with(&[0xEF, 0xBB, 0xBF])
                        || self.raw.starts_with(&[0xFF, 0xFE])
                        || self.raw.starts_with(&[0xFE, 0xFF]);
                    let has_newline = self.raw.iter().any(|&byte| byte == b'\n' || byte == b'\r');
                    if (has_bom || self.raw.len() >= 64 || has_newline) && (has_bom || self.raw.len() >= 4) {
                        let (encoding, skip) = Self::detect_encoding(&self.raw);
                        self.encoding = Some(encoding);
                        if skip > 0 && self.raw.len() >= skip {
                            self.raw.drain(..skip);
                        }
                    }
                }
                if let Some(encoding) = self.encoding {
                    self.decode_available(encoding, false);
                }
            }
            Err(_) => {
                self.finished = true;
                self.flush_all();
            }
        }
        self.take_lines()
    }

    fn flush_all(&mut self) {
        if self.encoding.is_none() {
            let (encoding, skip) = Self::detect_encoding(&self.raw);
            self.encoding = Some(encoding);
            if skip > 0 && self.raw.len() >= skip {
                self.raw.drain(..skip);
            }
        }
        if let Some(encoding) = self.encoding {
            self.decode_available(encoding, true);
        }
    }

    fn decode_available(&mut self, encoding: TextEncoding, eof: bool) {
        if self.raw.is_empty() {
            return;
        }
        match encoding {
            TextEncoding::Utf16Le => {
                let usable = self.raw.len() / 2 * 2;
                if usable > 0 {
                    let units: Vec<u16> = self.raw[..usable]
                        .chunks_exact(2)
                        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                        .collect();
                    self.text.push_str(&String::from_utf16_lossy(&units));
                }
                if eof {
                    self.raw.clear();
                } else {
                    self.raw.drain(..usable);
                }
            }
            TextEncoding::Utf16Be => {
                let usable = self.raw.len() / 2 * 2;
                if usable > 0 {
                    let units: Vec<u16> = self.raw[..usable]
                        .chunks_exact(2)
                        .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
                        .collect();
                    self.text.push_str(&String::from_utf16_lossy(&units));
                }
                if eof {
                    self.raw.clear();
                } else {
                    self.raw.drain(..usable);
                }
            }
            TextEncoding::Utf8OrOem => match std::str::from_utf8(&self.raw) {
                Ok(valid) => {
                    self.text.push_str(valid);
                    self.raw.clear();
                }
                Err(error) => {
                    let valid_up_to = error.valid_up_to();
                    if valid_up_to > 0 {
                        if let Ok(prefix) = std::str::from_utf8(&self.raw[..valid_up_to]) {
                            self.text.push_str(prefix);
                        }
                    }
                    match error.error_len() {
                        None if !eof => {
                            // Wait for the rest of a possibly split UTF-8 sequence.
                            self.raw.drain(..valid_up_to);
                        }
                        _ => {
                            // Invalid UTF-8: decode the remainder with the OEM code page.
                            self.raw.drain(..valid_up_to);
                            let remainder = std::mem::take(&mut self.raw);
                            self.text.push_str(&decode_oem(&remainder));
                        }
                    }
                }
            },
        }
    }

    fn push_line(&mut self, lines: &mut Vec<ConsoleLine>, line: String) {
        if line.is_empty() {
            self.line_overwritten = false;
            return;
        }
        let overwrite = self.line_overwritten;
        self.line_overwritten = false;
        lines.push(ConsoleLine {
            text: line,
            overwrite,
        });
    }

    fn take_lines(&mut self) -> Vec<ConsoleLine> {
        let mut lines = Vec::new();
        loop {
            let Some((position, ch)) = self
                .text
                .char_indices()
                .find(|(_, ch)| *ch == '\n' || *ch == '\r')
            else {
                break;
            };
            if ch == '\r' {
                let after = position + 1;
                if after >= self.text.len() && !self.finished {
                    // Wait for the next chunk to see whether a '\n' follows.
                    break;
                }
                let next = self.text[after..].chars().next();
                if next == Some('\n') {
                    // CRLF is a normal line break.
                    let line: String = self.text.drain(..position).collect();
                    self.text.drain(..2);
                    self.push_line(&mut lines, line);
                } else if next.is_none() {
                    // Trailing carriage return at end of output.
                    let line: String = self.text.drain(..position).collect();
                    self.text.drain(..1);
                    self.push_line(&mut lines, line);
                } else {
                    // Carriage return without newline: redraw the current line.
                    let line: String = self.text.drain(..position).collect();
                    self.text.drain(..1);
                    if !line.is_empty() {
                        self.line_overwritten = true;
                        lines.push(ConsoleLine {
                            text: line,
                            overwrite: true,
                        });
                    }
                }
            } else {
                let line: String = self.text.drain(..position).collect();
                self.text.drain(..1);
                self.push_line(&mut lines, line);
            }
        }
        if self.finished && !self.text.is_empty() {
            let line = std::mem::take(&mut self.text);
            self.push_line(&mut lines, line);
        }
        lines
    }
}

fn decode_oem(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    let wide = oem_bytes_to_wide(bytes);
    if wide.is_empty() {
        String::from_utf8_lossy(bytes).into_owned()
    } else {
        String::from_utf16_lossy(&wide)
    }
}

fn oem_bytes_to_wide(bytes: &[u8]) -> Vec<u16> {
    use windows::Win32::Globalization::{MultiByteToWideChar, MULTI_BYTE_TO_WIDE_CHAR_FLAGS};
    const CP_OEMCP: u32 = 1;
    const FLAGS: MULTI_BYTE_TO_WIDE_CHAR_FLAGS = MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0);
    // SAFETY: `bytes` is a valid slice for the duration of the call; passing
    // `None` as the output buffer queries the required UTF-16 length.
    unsafe {
        let needed = MultiByteToWideChar(CP_OEMCP, FLAGS, bytes, None);
        if needed <= 0 {
            return Vec::new();
        }
        let mut wide = vec![0u16; needed as usize];
        let written = MultiByteToWideChar(CP_OEMCP, FLAGS, bytes, Some(&mut wide));
        if written <= 0 {
            return Vec::new();
        }
        wide.truncate(written as usize);
        wide
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cli_task_ids() {
        assert_eq!(
            parse_cli_task(["--task=sfc"]),
            Some(DiagnosticKind::SfcScannow)
        );
        assert_eq!(
            parse_cli_task(["--task", "dism-check"]),
            Some(DiagnosticKind::DismCheckHealth)
        );
        assert_eq!(parse_cli_task(["--task=unknown"]), None);
        assert_eq!(parse_cli_task(["--other", "sfc"]), None);
    }

    #[test]
    fn decodes_utf16le_and_crlf_lines() {
        let text = "DISM\r\nLine two\r\n";
        let mut bytes = vec![0xFF, 0xFE];
        for unit in text.encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        let mut decoder = ConsoleDecoder::new(std::io::Cursor::new(bytes));
        let mut lines = Vec::new();
        while !decoder.finished() {
            lines.extend(decoder.read_lines());
        }
        assert_eq!(lines, vec![plain("DISM"), plain("Line two")]);
    }

    fn plain(text: &str) -> ConsoleLine {
        ConsoleLine {
            text: text.to_string(),
            overwrite: false,
        }
    }

    fn update(text: &str) -> ConsoleLine {
        ConsoleLine {
            text: text.to_string(),
            overwrite: true,
        }
    }

    #[test]
    fn carriage_return_redraws_the_current_line() {
        let bytes = b"Progress: 10%\rProgress: 20%\r\nDone\n";
        let mut decoder = ConsoleDecoder::new(std::io::Cursor::new(bytes.to_vec()));
        let mut lines = Vec::new();
        while !decoder.finished() {
            lines.extend(decoder.read_lines());
        }
        assert_eq!(
            lines,
            vec![update("Progress: 10%"), update("Progress: 20%"), plain("Done")]
        );
    }

    #[test]
    fn decodes_utf8_and_final_line_without_newline() {
        let bytes = b"first\nsecond\nlast without newline";
        let mut decoder = ConsoleDecoder::new(std::io::Cursor::new(bytes.to_vec()));
        let mut lines = Vec::new();
        while !decoder.finished() {
            lines.extend(decoder.read_lines());
        }
        assert_eq!(lines, vec![plain("first"), plain("second"), plain("last without newline")]);
    }

    #[test]
    fn decodes_utf16le_without_bom() {
        let mut bytes = Vec::new();
        for unit in "The component store is repairable.\r\n".encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        let mut decoder = ConsoleDecoder::new(std::io::Cursor::new(bytes));
        let mut lines = Vec::new();
        while !decoder.finished() {
            lines.extend(decoder.read_lines());
        }
        assert_eq!(lines, vec![plain("The component store is repairable.")]);
    }

    #[test]
    fn summary_detects_common_dism_and_sfc_outcomes() {
        let mut lines = VecDeque::new();
        lines.push_back("The component store is repairable.".to_string());
        let outcome = summarize_exit(DiagnosticKind::DismCheckHealth, Some(0), &lines);
        assert!(outcome.success);
        assert!(outcome.attention);
        assert!(outcome.summary.contains("repairable"));

        let mut lines = VecDeque::new();
        lines.push_back("Windows Resource Protection found corrupt files and successfully repaired them.".to_string());
        let outcome = summarize_exit(DiagnosticKind::SfcScannow, Some(0), &lines);
        assert!(outcome.success);
        assert!(!outcome.attention);
        assert!(outcome.summary.contains("repaired"));

        let outcome = summarize_exit(DiagnosticKind::DismCheckHealth, Some(740), &VecDeque::new());
        assert!(!outcome.success);
        assert!(outcome.summary.contains("Administrator"));
    }
}
