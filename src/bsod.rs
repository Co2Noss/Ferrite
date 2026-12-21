//! Local BSOD (bug check) history and crash dump analyzer.
//!
//! Reads bug check events (Event ID 1001) from the Windows System event log
//! with the built-in `wevtutil.exe` tool, lists crash dump files, and reads
//! the 32-byte minidump header. Nothing is uploaded or sent anywhere, and
//! no debugger symbols are downloaded.

use std::path::{Path, PathBuf};

/// Shown when the local WinDbg command-line debugger is not installed.
pub const WINDBG_MISSING: &str = "WinDbg (kd.exe) was not found. Install Debugging Tools for Windows from the Windows SDK to let Ferrite run !analyze -v on a dump and show the likely faulting driver and stack. Ferrite never downloads WinDbg.";

/// Stop code summary shown on the BSOD analyzer page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BugcheckInfo {
    pub name: &'static str,
    pub summary: &'static str,
    pub causes: &'static str,
    pub actions: &'static str,
}

/// One "The computer has rebooted from a bugcheck" record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CrashEvent {
    /// Raw `SystemTime` text from the event log.
    pub time_utc: String,
    pub time_secs: Option<u64>,
    pub code: u32,
    pub params: [u64; 4],
    /// False when the event text had no parameter list.
    pub has_params: bool,
    pub dump_path: Option<String>,
    pub report_id: Option<String>,
}

/// One crash dump file on disk.
#[derive(Clone, Debug)]
pub struct DumpFile {
    pub path: PathBuf,
    pub size: u64,
    /// File modification time, Unix seconds.
    pub modified_secs: Option<u64>,
    /// Timestamp from the minidump header when it is valid.
    pub header_secs: Option<u64>,
    /// False when the header could not be read or the file was too short.
    pub header_read: bool,
    /// True when opening the dump file failed (often needs Administrator).
    pub open_failed: bool,
    /// Index into `events` for the closest bug check record.
    pub matched_event: Option<usize>,
}

#[derive(Clone, Debug, Default)]
pub struct BsodReport {
    pub events: Vec<CrashEvent>,
    pub dumps: Vec<DumpFile>,
    pub events_error: Option<String>,
    /// Path to a local `kd.exe` when Debugging Tools for Windows is installed.
    pub windbg: Option<PathBuf>,
}

/// Key findings parsed from WinDbg `!analyze -v` output.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AnalyzeSummary {
    pub likely_driver: Option<String>,
    pub module_name: Option<String>,
    pub image_name: Option<String>,
    pub process_name: Option<String>,
    pub failure_bucket: Option<String>,
    pub stack: Vec<String>,
}

/// Result of one local `kd.exe -z <dump> -c "!analyze -v;q"` run.
#[derive(Clone, Debug)]
pub struct WindbgAnalysis {
    pub summary: AnalyzeSummary,
    pub raw_output: String,
}

/// Stop code names, explanations, causes, and repair hints for common codes.
pub fn bugcheck_info(code: u32) -> Option<BugcheckInfo> {
    let info = match code {
        0x0000_000A => BugcheckInfo {
            name: "IRQL_NOT_LESS_OR_EQUAL",
            summary: "A kernel-mode driver or Windows component accessed memory it was not allowed to touch.",
            causes: "A faulty, outdated, or conflicting driver; bad RAM; or aggressive overclocking.",
            actions: "Update or roll back GPU, network, and storage drivers. Run Memory Diagnostic if crashes repeat. Undo recent overclocking or tuning changes.",
        },
        0x0000_00D1 => BugcheckInfo {
            name: "DRIVER_IRQL_NOT_LESS_OR_EQUAL",
            summary: "A driver accessed pageable memory at an invalid interrupt request level (IRQL).",
            causes: "A faulty driver, especially network or storage drivers, or a damaged Windows component.",
            actions: "Update device drivers, check recent driver or VPN installs, and run SFC and DISM.",
        },
        0x0000_001E => BugcheckInfo {
            name: "KMODE_EXCEPTION_NOT_HANDLED",
            summary: "A kernel-mode program raised an exception that no handler caught.",
            causes: "A defective or incompatible driver, or damaged system files.",
            actions: "Update or remove recently added drivers and devices. Run SFC and DISM. Check RAM if it repeats.",
        },
        0x0000_003B => BugcheckInfo {
            name: "SYSTEM_SERVICE_EXCEPTION",
            summary: "A routine running in kernel mode raised an unhandled exception.",
            causes: "A driver (often graphics or security software), or corrupted system files.",
            actions: "Update GPU and chipset drivers, temporarily remove third-party antivirus or tuning tools, and run SFC.",
        },
        0x0000_0050 => BugcheckInfo {
            name: "PAGE_FAULT_IN_NONPAGED_AREA",
            summary: "Windows referenced memory that does not exist or is paged out when it should not be.",
            causes: "Faulty RAM, a bad driver, or a damaged file system or disk.",
            actions: "Run Memory Diagnostic and check the drive with manufacturer tools. Update drivers. Undo overclocking.",
        },
        0x0000_007E => BugcheckInfo {
            name: "SYSTEM_THREAD_EXCEPTION_NOT_HANDLED",
            summary: "A system thread raised an exception that no error handler caught.",
            causes: "A driver or hardware device that is incompatible with Windows.",
            actions: "Update drivers for recently changed hardware. Roll back the newest GPU or network driver. Check RAM.",
        },
        0x0000_009F => BugcheckInfo {
            name: "DRIVER_POWER_STATE_FAILURE",
            summary: "A driver failed to complete a power state change, usually during sleep or resume.",
            causes: "An outdated driver for a network, graphics, storage, or USB device, or a power setting conflict.",
            actions: "Update device drivers and the BIOS or firmware. Disable fast startup or sleep briefly to test. Check which device woke or blocked sleep.",
        },
        0x0000_00C2 => BugcheckInfo {
            name: "BAD_POOL_CALLER",
            summary: "A kernel-mode thread made an invalid request to the memory pool.",
            causes: "A defective driver, often storage, backup, or antivirus filter drivers.",
            actions: "Update or remove recent drivers and filter software. Run Driver Verifier only if you can undo it. Check RAM.",
        },
        0x0000_00C4 => BugcheckInfo {
            name: "DRIVER_VERIFIER_DETECTED_VIOLATION",
            summary: "Driver Verifier found a driver breaking memory or IRQL rules.",
            causes: "A driver selected by Driver Verifier made an invalid call.",
            actions: "Open Driver Verifier Manager and remove the checked driver after updating it. If you cannot start Windows, use System Restore or Safe Mode to disable Driver Verifier.",
        },
        0x0000_0019 => BugcheckInfo {
            name: "BAD_POOL_HEADER",
            summary: "The memory pool header was corrupted.",
            causes: "A driver writing past its buffer, or faulty RAM.",
            actions: "Update drivers, run Memory Diagnostic, and run SFC and DISM.",
        },
        0x0000_001A => BugcheckInfo {
            name: "MEMORY_MANAGEMENT",
            summary: "A severe memory management error occurred in the kernel.",
            causes: "Faulty RAM, a faulty driver, or a damaged page file or disk.",
            actions: "Run Memory Diagnostic, update drivers, and check the drive and page file settings.",
        },
        0x0000_0024 => BugcheckInfo {
            name: "NTFS_FILE_SYSTEM",
            summary: "The NTFS file system driver found an error on disk.",
            causes: "A damaged disk, file system corruption, or a storage driver problem.",
            actions: "Back up important data. Run chkdsk and check the drive health with the manufacturer tool. Update storage drivers.",
        },
        0x0000_004E => BugcheckInfo {
            name: "PFN_LIST_CORRUPT",
            summary: "The page frame number (PFN) list was corrupted.",
            causes: "A bad driver or faulty RAM.",
            actions: "Run Memory Diagnostic, update drivers, and check for disk errors.",
        },
        0x0000_007A => BugcheckInfo {
            name: "KERNEL_DATA_INPAGE_ERROR",
            summary: "A page of kernel data could not be read from the page file or disk.",
            causes: "A failing disk or cable, a storage driver problem, or bad RAM.",
            actions: "Check disk and cable health, back up data, update storage drivers, and run chkdsk.",
        },
        0x0000_007B => BugcheckInfo {
            name: "INACCESSIBLE_BOOT_DEVICE",
            summary: "Windows could not access the system partition during startup.",
            causes: "A storage controller or driver change, a wrong BIOS storage mode, or a damaged disk.",
            actions: "Check BIOS storage mode (AHCI or RAID) and boot order. Use Windows Recovery to roll back a recent driver or update. Check the drive.",
        },
        0x0000_00F4 => BugcheckInfo {
            name: "CRITICAL_OBJECT_TERMINATION",
            summary: "A process that Windows needs to run was stopped unexpectedly.",
            causes: "A system file, disk, or critical driver failure.",
            actions: "Run SFC and DISM, check the drive health, and update storage drivers.",
        },
        0x0000_00FC => BugcheckInfo {
            name: "ATTEMPTED_EXECUTE_OF_NOEXECUTE_MEMORY",
            summary: "A program tried to run code from memory marked as non-executable.",
            causes: "A faulty driver, or a malware or security software conflict.",
            actions: "Update drivers, scan with Microsoft Defender, and remove recently installed security or tuning software.",
        },
        0x0000_00C1 => BugcheckInfo {
            name: "SPECIAL_POOL_DETECTED_MEMORY_CORRUPTION",
            summary: "A driver corrupted a special pool allocation.",
            causes: "A driver writing outside its allocated buffer.",
            actions: "Update drivers, especially graphics, network, and security drivers.",
        },
        0x0000_00EF => BugcheckInfo {
            name: "CRITICAL_PROCESS_DIED",
            summary: "A process that Windows needs in order to run ended unexpectedly.",
            causes: "Damaged system files, a storage or file system error, a faulty driver, or malware.",
            actions: "Run SFC and DISM, check the drive, update drivers, and scan for malware.",
        },
        0x0000_0101 => BugcheckInfo {
            name: "CLOCK_WATCHDOG_TIMEOUT",
            summary: "A processor did not respond to a clock interrupt in time.",
            causes: "CPU instability from overclocking, undervolting, overheating, or power settings; a driver or firmware bug.",
            actions: "Reset BIOS to defaults. Check CPU temperatures and cooling. Update the BIOS. Undo overclocking or undervolting.",
        },
        0x0000_0109 => BugcheckInfo {
            name: "CRITICAL_STRUCTURE_CORRUPTION",
            summary: "A critical kernel structure was modified, and the modification was not expected.",
            causes: "A driver or software patching the kernel, a hardware fault, or row hammer style corruption.",
            actions: "Remove unsupported kernel-patching tools and old anti-cheat or security drivers. Update firmware. Check RAM with extended tests.",
        },
        0x0000_0116 => BugcheckInfo {
            name: "VIDEO_TDR_FAILURE",
            summary: "The graphics driver stopped responding and Windows could not recover it.",
            causes: "An unstable GPU driver, GPU overheating or overclocking, an underpowered power supply, or faulty VRAM.",
            actions: "Reinstall the GPU driver with a clean install. Check GPU temperatures and power. Remove GPU overclocks.",
        },
        0x0000_0117 => BugcheckInfo {
            name: "VIDEO_TDR_TIMEOUT_DETECTED",
            summary: "The graphics driver failed to respond within the allowed time.",
            causes: "An unstable GPU driver, GPU overclocking or overheating, or a hardware fault.",
            actions: "Reinstall the GPU driver. Check GPU temperatures, power, and overclocks. Test with another driver version.",
        },
        0x0000_0119 => BugcheckInfo {
            name: "VIDEO_SCHEDULER_INTERNAL_ERROR",
            summary: "The graphics scheduler detected an internal error.",
            causes: "A GPU driver bug, unstable overclock, or faulty graphics hardware.",
            actions: "Update or clean-install the GPU driver. Remove GPU overclocks. Check temperatures and power.",
        },
        0x0000_0124 => BugcheckInfo {
            name: "WHEA_UNCORRECTABLE_ERROR",
            summary: "Windows Hardware Error Architecture reported a fatal hardware error.",
            causes: "Faulty CPU, RAM, PCIe device, or power delivery; overheating; or unstable overclocking or undervolting.",
            actions: "Reset BIOS to defaults and check temperatures. Undo overclocking or undervolting. Test RAM with Memory Diagnostic and update the BIOS.",
        },
        0x0000_0133 => BugcheckInfo {
            name: "DPC_WATCHDOG_VIOLATION",
            summary: "A deferred procedure call or interrupt service routine ran too long.",
            causes: "An outdated or buggy driver (often storage, network, or chipset), or firmware issues.",
            actions: "Update chipset, storage, network, and GPU drivers. Update the BIOS and check for SSD firmware updates.",
        },
        0x0000_0139 => BugcheckInfo {
            name: "KERNEL_SECURITY_CHECK_FAILURE",
            summary: "The kernel detected corruption of a security-critical data structure.",
            causes: "A faulty driver, damaged system files, or bad RAM.",
            actions: "Update drivers, run SFC and DISM, and run Memory Diagnostic.",
        },
        0x0000_009C => BugcheckInfo {
            name: "MACHINE_CHECK_EXCEPTION",
            summary: "The CPU reported a hardware machine check exception.",
            causes: "CPU overheating, unstable overclocking or voltage settings, a failing CPU or motherboard, or a power problem.",
            actions: "Reset BIOS to defaults, check CPU cooling and power, and update the BIOS. Test with hardware diagnostics.",
        },
        0x0000_00A0 => BugcheckInfo {
            name: "INTERNAL_POWER_ERROR",
            summary: "The power policy manager found a fatal error, often during sleep, hibernate, or resume.",
            causes: "A power management driver or firmware bug, or a failing storage device during resume.",
            actions: "Update the BIOS and chipset and storage drivers. Test with fast startup and hibernation disabled.",
        },
        _ => return None,
    };
    Some(info)
}

/// Short display name such as `0x0000000A · IRQL_NOT_LESS_OR_EQUAL`.
pub fn bugcheck_name(code: u32) -> String {
    match bugcheck_info(code) {
        Some(info) => format!("0x{code:08X} · {}", info.name),
        None => format!("0x{code:08X} · Unknown stop code"),
    }
}

/// Human labels for the four bug check parameters.
pub fn parameter_labels(code: u32) -> [&'static str; 4] {
    match code {
        0x0000_000A | 0x0000_0050 => [
            "Memory referenced",
            "IRQL at the time",
            "Access type (0 read, 1 write, 2 execute, 8 execute)",
            "Address of the instruction",
        ],
        0x0000_00D1 => [
            "Memory referenced",
            "IRQL at the time",
            "Access type (0 read, 1 write, 8 execute)",
            "Address of the instruction",
        ],
        0x0000_007E => [
            "Exception code",
            "Address of the exception",
            "Exception parameter 0",
            "Exception parameter 1",
        ],
        0x0000_0116 | 0x0000_0117 | 0x0000_0119 => [
            "Graphics adapter and driver context",
            "Graphics driver internal data",
            "Graphics driver internal data",
            "Graphics driver internal data",
        ],
        0x0000_0124 => [
            "Error source",
            "Error type",
            "Error record address",
            "Error record",
        ],
        0x0000_00EF => [
            "Process object",
            "Process ID",
            "Reserved",
            "Reserved",
        ],
        0x0000_0139 => [
            "Bug check subtype",
            "Argument 2",
            "Argument 3",
            "Argument 4",
        ],
        _ => ["Parameter 1", "Parameter 2", "Parameter 3", "Parameter 4"],
    }
}

fn parse_hex_u64(text: &str) -> Option<u64> {
    let trimmed = text.trim();
    let hex = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
        .unwrap_or(trimmed);
    if hex.is_empty() || hex.len() > 16 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    u64::from_str_radix(hex, 16).ok()
}

fn parse_hex_u32(text: &str) -> Option<u32> {
    parse_hex_u64(text).and_then(|value| u32::try_from(value).ok())
}

/// Parse `0x0000000a (0x111, 0x2, 0x3, 0xfffff80011223344)`.
pub fn parse_bugcheck(param1: &str) -> Option<(u32, [u64; 4], bool)> {
    let text = param1.trim();
    let code_part = text
        .split(|ch: char| ch.is_whitespace() || ch == '(')
        .next()
        .unwrap_or("");
    let code = parse_hex_u32(code_part)?;
    let mut params = [0u64; 4];
    let mut has_params = false;
    if let (Some(start), Some(end)) = (text.find('('), text.rfind(')')) {
        if end > start {
            has_params = true;
            let inner = &text[start + 1..end];
            for (index, part) in inner.split(',').take(4).enumerate() {
                params[index] = parse_hex_u64(part).unwrap_or(0);
            }
        }
    }
    Some((code, params, has_params))
}

fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let yoe = (year - era * 400) as u64;
    let mp = if month > 2 { month - 3 } else { month + 9 } as u64;
    let doy = (153 * mp + 2) / 5 + day as u64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

/// Parse an ISO 8601 UTC time such as `2026-12-16T04:14:37.2607592Z` to
/// seconds since the Unix epoch.
pub fn parse_utc_secs(text: &str) -> Option<u64> {
    let text = text.trim();
    if text.len() < 19 || text.as_bytes().get(10) != Some(&b'T') {
        return None;
    }
    let year: i64 = text.get(0..4)?.parse().ok()?;
    let month: u32 = text.get(5..7)?.parse().ok()?;
    let day: u32 = text.get(8..10)?.parse().ok()?;
    let hour: u64 = text.get(11..13)?.parse().ok()?;
    let minute: u64 = text.get(14..16)?.parse().ok()?;
    let second: u64 = text.get(17..19)?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let days = days_from_civil(year, month, day);
    if days < 0 {
        return None;
    }
    Some(days as u64 * 86_400 + hour * 3_600 + minute * 60 + second.min(59))
}

fn xml_unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

fn extract_between<'a>(text: &'a str, start: &str, end: &str) -> Option<&'a str> {
    let offset = text.find(start)? + start.len();
    let rest = &text[offset..];
    let length = rest.find(end)?;
    Some(rest[..length].trim())
}

fn extract_data(block: &str, name: &str) -> Option<String> {
    let start = format!("Name='{name}'>");
    extract_between(block, &start, "</Data>").map(xml_unescape)
}

/// Parse `wevtutil qe ... /f:xml` output. Keeps only WER bug check records.
pub fn parse_wevtutil_events(xml: &str) -> Vec<CrashEvent> {
    let mut events = Vec::new();
    let mut cursor = 0usize;
    while let Some(relative) = xml[cursor..].find("<Event") {
        let start = cursor + relative;
        let Some(end_relative) = xml[start..].find("</Event>") else {
            break;
        };
        let end = start + end_relative;
        let block = &xml[start..end];
        cursor = end + "</Event>".len();
        if !block.contains("Microsoft-Windows-WER-SystemErrorReporting") {
            continue;
        }
        let Some(param1) = extract_data(block, "param1") else {
            continue;
        };
        let Some((code, params, has_params)) = parse_bugcheck(&param1) else {
            continue;
        };
        let time_utc = extract_between(block, "TimeCreated SystemTime='", "'")
            .unwrap_or_default()
            .to_string();
        let time_secs = parse_utc_secs(&time_utc);
        let dump_path = extract_data(block, "param2")
            .map(|text| text.trim_matches('\0').trim().to_string())
            .filter(|text| !text.is_empty());
        let report_id = extract_data(block, "param3")
            .map(|text| text.trim_matches('\0').trim().to_string())
            .filter(|text| !text.is_empty());
        events.push(CrashEvent {
            time_utc,
            time_secs,
            code,
            params,
            has_params,
            dump_path,
            report_id,
        });
    }
    events
}

/// Read the timestamp from a 32-byte minidump header (or a longer buffer
/// starting with one). Returns `None` for other files and invalid times.
pub fn parse_dump_header(bytes: &[u8]) -> Option<u64> {
    if bytes.len() < 32 || &bytes[0..4] != b"MDMP" {
        return None;
    }
    let version = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    if version & 0xffff != 0xA793 {
        return None;
    }
    let stamp = u32::from_le_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]) as u64;
    if stamp < 946_684_800 {
        return None;
    }
    Some(stamp)
}

fn field_after_colon(line: &str, key: &str) -> Option<String> {
    let value = line.strip_prefix(key)?.trim();
    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

/// Extract the likely driver, module fields, and stack from `!analyze -v`
/// output. Missing or malformed sections leave the matching field empty.
pub fn parse_analyze_output(output: &str) -> AnalyzeSummary {
    let lines: Vec<&str> = output.lines().map(|line| line.trim_end()).collect();
    let mut summary = AnalyzeSummary::default();
    for line in &lines {
        let trimmed = line.trim();
        if summary.likely_driver.is_none()
            && trimmed
                .to_ascii_lowercase()
                .starts_with("probably caused by")
        {
            if let Some((_, value)) = trimmed.split_once(':') {
                let value = value.trim();
                let lower = value.to_ascii_lowercase();
                let unknown = value.is_empty()
                    || lower == "unknown"
                    || lower.starts_with("unknown_image")
                    || lower.starts_with("unknown_module")
                    || lower.contains("analysis_inconclusive");
                if !unknown {
                    summary.likely_driver = Some(value.to_string());
                }
            }
        }
        if summary.module_name.is_none() {
            summary.module_name = field_after_colon(trimmed, "MODULE_NAME:");
        }
        if summary.image_name.is_none() {
            summary.image_name = field_after_colon(trimmed, "IMAGE_NAME:");
        }
        if summary.process_name.is_none() {
            summary.process_name = field_after_colon(trimmed, "PROCESS_NAME:");
        }
        if summary.failure_bucket.is_none() {
            summary.failure_bucket = field_after_colon(trimmed, "FAILURE_BUCKET_ID:");
        }
    }
    if let Some(start) = lines
        .iter()
        .position(|line| line.trim_start().starts_with("STACK_TEXT:"))
    {
        for line in lines.iter().skip(start + 1) {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                if !summary.stack.is_empty() {
                    break;
                }
                continue;
            }
            if looks_like_stack_frame(trimmed) {
                if summary.stack.len() >= 40 {
                    break;
                }
                summary.stack.push(trimmed.to_string());
                continue;
            }
            // Skip leading warnings such as "Stack unwind information not
            // available" before the first real frame; stop at later headers.
            if summary.stack.is_empty()
                && (trimmed.starts_with("WARNING")
                    || trimmed.starts_with("Unable to load")
                    || trimmed.starts_with("***"))
            {
                continue;
            }
            break;
        }
    }
    summary
}

fn looks_like_stack_frame(line: &str) -> bool {
    let Some(first) = line.split_whitespace().next() else {
        return false;
    };
    let hex_digits = first
        .chars()
        .filter(|ch| ch.is_ascii_hexdigit())
        .count();
    let token_ok = hex_digits >= 4
        && first
            .chars()
            .all(|ch| ch.is_ascii_hexdigit() || ch == '`');
    token_ok && (line.contains('`') || line.contains('!') || line.contains(':'))
}

/// Locate a local `kd.exe` from the Windows Kits registry value, the default
/// SDK folders, or `PATH`. Returns `None` when the debugging tools are missing.
pub fn find_windbg() -> Option<PathBuf> {
    use winreg::enums::HKEY_LOCAL_MACHINE;
    use winreg::RegKey;

    let mut candidates: Vec<PathBuf> = Vec::new();
    for path in [
        r"SOFTWARE\WOW6432Node\Microsoft\Windows Kits\Installed Roots",
        r"SOFTWARE\Microsoft\Windows Kits\Installed Roots",
    ] {
        if let Ok(key) = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(path) {
            if let Ok(root) = key.get_value::<String, _>("KitsRoot10") {
                let root = root.trim().trim_end_matches('\\');
                if !root.is_empty() {
                    candidates.push(
                        PathBuf::from(root)
                            .join("Debuggers")
                            .join("x64")
                            .join("kd.exe"),
                    );
                }
            }
        }
    }
    for variable in ["ProgramFiles(x86)", "ProgramFiles"] {
        if let Some(base) = std::env::var_os(variable) {
            if !base.is_empty() {
                candidates.push(
                    PathBuf::from(base)
                        .join("Windows Kits")
                        .join("10")
                        .join("Debuggers")
                        .join("x64")
                        .join("kd.exe"),
                );
            }
        }
    }
    if let Some(path_value) = std::env::var_os("PATH") {
        for folder in std::env::split_paths(&path_value) {
            if !folder.as_os_str().is_empty() {
                candidates.push(folder.join("kd.exe"));
            }
        }
    }
    candidates.into_iter().find(|candidate| candidate.is_file())
}

fn truncate_output(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_string();
    }
    let mut cut = max_bytes;
    while cut > 0 && !text.is_char_boundary(cut) {
        cut -= 1;
    }
    let mut out = text[..cut].to_string();
    out.push_str("\n… output truncated by Ferrite.");
    out
}

/// Local folder passed to WinDbg with `-y`. No symbol server is used.
pub fn local_symbols_dir() -> PathBuf {
    crate::winutil::local_app_data_dir()
        .map(|base| base.join("Ferrite").join("symbols"))
        .unwrap_or_else(|| std::env::temp_dir().join("ferrite-symbols"))
}

#[cfg(windows)]
fn spawn_reader<R: std::io::Read + Send + 'static>(
    mut reader: R,
    limit: usize,
) -> std::sync::mpsc::Receiver<Vec<u8>> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut data = Vec::new();
        let mut buffer = [0u8; 8192];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(count) => {
                    let remaining = limit.saturating_sub(data.len());
                    if remaining > 0 {
                        data.extend_from_slice(&buffer[..count.min(remaining)]);
                    }
                }
                Err(_) => break,
            }
        }
        let _ = tx.send(data);
    });
    rx
}

#[cfg(windows)]
#[derive(Debug)]
struct CapturedRun {
    success: bool,
    output: String,
}

/// Run a local program hidden, capture stdout and stderr up to `capture_limit`
/// bytes per stream, and stop the process on cancel or after `timeout`.
/// Reader threads are detached after a short wait on the result channel, so
/// an inherited pipe handle cannot hang the caller after the child exits.
#[cfg(windows)]
fn run_captured(
    program: &Path,
    args: &[std::ffi::OsString],
    cancel: &std::sync::atomic::AtomicBool,
    timeout: std::time::Duration,
    capture_limit: usize,
    label: &str,
) -> Result<CapturedRun, String> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|error| format!("Could not start {label}: {error}"))?;
    let stdout_rx = child
        .stdout
        .take()
        .map(|stdout| spawn_reader(stdout, capture_limit));
    let stderr_rx = child
        .stderr
        .take()
        .map(|stderr| spawn_reader(stderr, capture_limit));

    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if cancel.load(Ordering::Relaxed) {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("{label} analysis was cancelled."));
                }
                if started.elapsed() > timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!(
                        "{label} did not finish within {} seconds and was stopped.",
                        timeout.as_secs()
                    ));
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("Could not wait for {label}: {error}"));
            }
        }
    };
    let collect = |rx: Option<std::sync::mpsc::Receiver<Vec<u8>>>| {
        rx.and_then(|rx| rx.recv_timeout(Duration::from_secs(5)).ok())
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            .unwrap_or_default()
    };
    let stdout = collect(stdout_rx);
    let stderr = collect(stderr_rx);
    let output = match (stdout.is_empty(), stderr.is_empty()) {
        (false, false) => format!("{stdout}{stderr}"),
        (false, true) => stdout,
        (true, false) => stderr,
        (true, true) => String::new(),
    };
    Ok(CapturedRun {
        success: status.success(),
        output,
    })
}

/// Run WinDbg `kd.exe` locally on one dump with `!analyze -v`. Only a local
/// symbols folder is passed with `-y`, so kd never uses a symbol server.
/// Output is captured, never uploaded, and the process is stopped on cancel
/// or after 180 seconds.
#[cfg(windows)]
pub fn analyze_dump(
    dump: &Path,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<WindbgAnalysis, String> {
    use std::ffi::OsString;
    use std::time::Duration;

    const CAPTURE_LIMIT: usize = 2 * 1024 * 1024;
    const DISPLAY_LIMIT: usize = 200_000;
    const TIMEOUT: Duration = Duration::from_secs(180);

    let kd = find_windbg().ok_or_else(|| WINDBG_MISSING.to_string())?;
    let meta = std::fs::symlink_metadata(dump)
        .map_err(|error| format!("Could not read {}: {error}", dump.display()))?;
    if crate::cleaner::is_link_like(&meta) || !meta.is_file() {
        return Err("The selected dump is not a regular file.".to_string());
    }
    let symbols_dir = local_symbols_dir();
    let _ = std::fs::create_dir_all(&symbols_dir);
    let args: Vec<OsString> = vec![
        OsString::from("-z"),
        dump.as_os_str().to_os_string(),
        OsString::from("-y"),
        symbols_dir.as_os_str().to_os_string(),
        OsString::from("-c"),
        OsString::from("!analyze -v;q"),
    ];
    let run = run_captured(&kd, &args, cancel, TIMEOUT, CAPTURE_LIMIT, "WinDbg")?;
    let summary = parse_analyze_output(&run.output);
    if !run.success && summary.likely_driver.is_none() && summary.stack.is_empty() {
        let detail = run.output.trim();
        return Err(if detail.is_empty() {
            "WinDbg exited without output.".to_string()
        } else {
            format!(
                "WinDbg failed: {}",
                truncate_output(detail, 400).replace('\n', " ")
            )
        });
    }
    Ok(WindbgAnalysis {
        summary,
        raw_output: truncate_output(&run.output, DISPLAY_LIMIT),
    })
}

/// Index of the nearest bug check event within 15 minutes of the dump time.
pub fn match_event(events: &[CrashEvent], dump_secs: Option<u64>) -> Option<usize> {
    let dump_secs = dump_secs?;
    let mut best: Option<(usize, u64)> = None;
    for (index, event) in events.iter().enumerate() {
        let Some(event_secs) = event.time_secs else {
            continue;
        };
        let difference = event_secs.abs_diff(dump_secs);
        if difference <= 900 && best.map_or(true, |(_, current)| difference < current) {
            best = Some((index, difference));
        }
    }
    best.map(|(index, _)| index)
}

#[cfg(windows)]
fn list_dumps() -> Vec<DumpFile> {
    use std::fs;
    use std::io::Read;

    let mut paths: Vec<PathBuf> = Vec::new();
    let minidump_dir = crate::winutil::windows_dir().join("Minidump");
    if let Ok(entries) = fs::read_dir(&minidump_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| extension.eq_ignore_ascii_case("dmp"))
            {
                paths.push(path);
            }
        }
    }
    let memory_dump = crate::winutil::windows_dir().join("MEMORY.DMP");
    if memory_dump.exists() {
        paths.push(memory_dump);
    }

    let mut dumps = Vec::new();
    for path in paths {
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if crate::cleaner::is_link_like(&meta) || !meta.is_file() {
            continue;
        }
        let modified_secs = meta
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|duration| duration.as_secs());
        let (header_secs, header_read, open_failed) = match fs::File::open(&path) {
            Ok(mut file) => {
                let mut buffer = [0u8; 32];
                match file.read_exact(&mut buffer) {
                    Ok(()) => (parse_dump_header(&buffer), true, false),
                    Err(_) => (None, false, false),
                }
            }
            Err(_) => (None, false, true),
        };
        dumps.push(DumpFile {
            path,
            size: meta.len(),
            modified_secs,
            header_secs,
            header_read,
            open_failed,
            matched_event: None,
        });
    }
    dumps.sort_by(|a, b| {
        let left = a.header_secs.or(a.modified_secs).unwrap_or(0);
        let right = b.header_secs.or(b.modified_secs).unwrap_or(0);
        right
            .cmp(&left)
            .then_with(|| a.path.cmp(&b.path))
    });
    dumps
}

#[cfg(windows)]
fn query_events() -> Result<Vec<CrashEvent>, String> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const MAX_EVENTS: usize = 40;
    let tool = crate::winutil::system32_dir().join("wevtutil.exe");
    let output = Command::new(&tool)
        .args([
            "qe",
            "System",
            "/q:*[System[(EventID=1001)]]",
            "/c:40",
            "/rd:true",
            "/f:xml",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|error| format!("Could not start wevtutil.exe: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            format!("wevtutil.exe failed with {}.", output.status)
        } else {
            stderr
        });
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let mut events = parse_wevtutil_events(&text);
    events.truncate(MAX_EVENTS);
    Ok(events)
}

/// Load crash events and dump files. Runs on a background thread.
#[cfg(windows)]
pub fn load_report() -> BsodReport {
    let (events, events_error) = match query_events() {
        Ok(events) => (events, None),
        Err(message) => (Vec::new(), Some(message)),
    };
    let mut dumps = list_dumps();
    for dump in &mut dumps {
        let dump_secs = dump.header_secs.or(dump.modified_secs);
        dump.matched_event = match_event(&events, dump_secs);
    }
    BsodReport {
        events,
        dumps,
        events_error,
        windbg: find_windbg(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describes_known_stop_codes() {
        let info = bugcheck_info(0x0A).expect("IRQL info");
        assert_eq!(info.name, "IRQL_NOT_LESS_OR_EQUAL");
        assert!(!info.summary.is_empty());
        assert!(bugcheck_name(0x0A).contains("IRQL_NOT_LESS_OR_EQUAL"));
        assert!(bugcheck_name(0xDEAD_BEEF).contains("Unknown stop code"));
        assert!(bugcheck_info(0xDEAD_BEEF).is_none());
        assert!(WINDBG_MISSING.contains("kd.exe"));
        assert_eq!(parameter_labels(0x0A)[0], "Memory referenced");
        assert_eq!(parameter_labels(0x1234)[0], "Parameter 1");
    }

    #[test]
    fn parses_bugcheck_text() {
        let (code, params, present) = parse_bugcheck(
            "0x0000000a (0x0000000000001234, 0x0000000000000002, 0x0000000000000001, 0xfffff80011223344)",
        )
        .expect("parse bug check");
        assert_eq!(code, 0x0A);
        assert!(present);
        assert_eq!(
            params,
            [
                0x1234,
                0x2,
                0x1,
                0xffff_f800_1122_3344
            ]
        );
        assert!(parse_bugcheck("not a bugcheck").is_none());
        let (code, params, present) = parse_bugcheck("0x00000133").expect("no params");
        assert_eq!(code, 0x133);
        assert!(!present);
        assert_eq!(params, [0; 4]);
    }

    #[test]
    fn parses_utc_timestamps() {
        assert_eq!(parse_utc_secs("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            parse_utc_secs("2026-12-20T15:30:45.1234567Z"),
            Some(1_797_780_645)
        );
        assert_eq!(parse_utc_secs("2026-01-15T12:00:00.0000000Z"), Some(1_768_478_400));
        assert!(parse_utc_secs("bad").is_none());
    }

    #[test]
    fn parses_wer_events_and_skips_other_sources() {
        let xml = "<Event><System><Provider Name='Microsoft-Windows-WER-SystemErrorReporting'/><EventID>1001</EventID><TimeCreated SystemTime='2026-01-15T12:00:00.0000000Z'/></System><EventData><Data Name='param1'>0x0000000a (0x0000000000001234, 0x0000000000000002, 0x0000000000000001, 0xfffff80011223344)</Data><Data Name='param2'>C:\\WINDOWS\\MEMORY.DMP</Data><Data Name='param3'>11111111-2222-3333-4444-555555555555</Data></EventData></Event><Event><System><Provider Name='Other-Provider'/></System><EventData><Data Name='param1'>0x0000000a (0x1)</Data></EventData></Event>";
        let events = parse_wevtutil_events(xml);
        assert_eq!(events.len(), 1);
        let event = &events[0];
        assert_eq!(event.code, 0x0A);
        assert_eq!(event.time_secs, Some(1_768_478_400));
        assert_eq!(event.dump_path.as_deref(), Some("C:\\WINDOWS\\MEMORY.DMP"));
        assert_eq!(
            event.report_id.as_deref(),
            Some("11111111-2222-3333-4444-555555555555")
        );
    }

    #[test]
    fn parses_windbg_analyze_output_with_driver_and_stack() {
        let output = "*******************************************************************************\n*                        Bugcheck Analysis                                    *\n*******************************************************************************\n\nIRQL_NOT_LESS_OR_EQUAL (a)\nArguments:\nArg1: 0000000000001234\n\nPROCESS_NAME:  chrome.exe\n\nSTACK_TEXT:  \nfffff800`11223344 fffff800`55667788 : 00000000`0000000a : nt!KeBugCheckEx\nfffff800`11223348 fffff800`55667790 : 00000000`0000000a : foo!ReadRegister+0x1c\nfffff800`1122334c fffff800`55667798 : 00000000`0000000a : nt!KiBugCheckDispatch+0x69\n\nSYMBOL_NAME:  foo+1c\n\nMODULE_NAME: foo\nIMAGE_NAME:  foo.sys\nFAILURE_BUCKET_ID:  0xA_foo!ReadRegister\nProbably caused by : foo.sys ( foo+0x1c )\n";
        let summary = parse_analyze_output(output);
        assert_eq!(summary.likely_driver.as_deref(), Some("foo.sys ( foo+0x1c )"));
        assert_eq!(summary.module_name.as_deref(), Some("foo"));
        assert_eq!(summary.image_name.as_deref(), Some("foo.sys"));
        assert_eq!(summary.process_name.as_deref(), Some("chrome.exe"));
        assert_eq!(summary.failure_bucket.as_deref(), Some("0xA_foo!ReadRegister"));
        assert_eq!(summary.stack.len(), 3);
        assert!(summary.stack[0].contains("nt!KeBugCheckEx"));
        assert!(summary.stack[1].contains("foo!ReadRegister"));
    }

    #[test]
    fn analyze_output_without_symbols_stays_honest() {
        let output = "Bugcheck Analysis\nProbably caused by : Unknown_Image ( ANALYSIS_INCONCLUSIVE )\nSTACK_TEXT:  \nWARNING: Stack unwind information not available. Following frames may be wrong.\nfffff800`11223344 : nt!KeBugCheckEx\nfffff800`55667788 : 00000000`0000000a : nt!KiBugCheckDispatch\n\nMODULE_NAME: nt\n";
        let summary = parse_analyze_output(output);
        assert_eq!(summary.likely_driver, None);
        assert_eq!(summary.stack.len(), 2);
        assert_eq!(summary.module_name.as_deref(), Some("nt"));
        let empty = parse_analyze_output("kd: could not open dump\n");
        assert_eq!(empty, AnalyzeSummary::default());
        let unknown = parse_analyze_output("Probably caused by : Unknown\n");
        assert_eq!(unknown.likely_driver, None);
    }

    #[cfg(windows)]
    #[test]
    fn run_captured_returns_output_and_exit_state() {
        use std::ffi::OsString;
        use std::sync::atomic::AtomicBool;
        use std::time::Duration;

        let cmd = crate::winutil::system32_dir().join("cmd.exe");
        let args: Vec<OsString> = ["/C", "echo kd-output-marker & exit /b 3"]
            .iter()
            .map(OsString::from)
            .collect();
        let cancel = AtomicBool::new(false);
        let run = run_captured(&cmd, &args, &cancel, Duration::from_secs(15), 64 * 1024, "Test")
            .expect("run cmd");
        assert!(!run.success);
        assert!(run.output.contains("kd-output-marker"), "{}", run.output);
    }

    #[cfg(windows)]
    #[test]
    fn run_captured_stops_process_on_cancel_and_timeout() {
        use std::ffi::OsString;
        use std::sync::atomic::AtomicBool;
        use std::time::Duration;

        let cmd = crate::winutil::system32_dir().join("cmd.exe");
        let args: Vec<OsString> = ["/C", "ping -n 20 127.0.0.1 > nul"]
            .iter()
            .map(OsString::from)
            .collect();
        let cancel = AtomicBool::new(true);
        let err = run_captured(&cmd, &args, &cancel, Duration::from_secs(15), 4096, "Test")
            .expect_err("cancel should stop the child");
        assert!(err.contains("cancelled"), "{err}");
        let cancel = AtomicBool::new(false);
        let err = run_captured(&cmd, &args, &cancel, Duration::from_millis(150), 4096, "Test")
            .expect_err("timeout should stop the child");
        assert!(err.contains("did not finish"), "{err}");
    }

    #[test]
    fn truncates_long_windbg_output_safely() {
        let text = "abcé";
        let cut = truncate_output(text, 4);
        assert!(cut.starts_with("abc"));
        assert!(cut.contains("truncated"));
        assert_eq!(truncate_output("short", 100), "short");
    }

    #[test]
    fn parses_minidump_header_and_matches_events() {
        let mut header = [0u8; 32];
        header[0..4].copy_from_slice(b"MDMP");
        header[4..8].copy_from_slice(&0xA793u32.to_le_bytes());
        header[20..24].copy_from_slice(&1_768_478_400u32.to_le_bytes());
        assert_eq!(parse_dump_header(&header), Some(1_768_478_400));
        let mut bad = header;
        bad[0] = b'X';
        assert_eq!(parse_dump_header(&bad), None);
        assert_eq!(parse_dump_header(&header[..16]), None);

        let events = vec![
            CrashEvent {
                time_utc: "2026-01-15T12:00:00Z".to_string(),
                time_secs: Some(1_768_478_400),
                code: 0x0A,
                params: [0; 4],
                has_params: true,
                dump_path: None,
                report_id: None,
            },
            CrashEvent {
                time_utc: "2026-01-01T15:00:00Z".to_string(),
                time_secs: Some(1_768_478_400 - 1_200_000),
                code: 0xEF,
                params: [0; 4],
                has_params: true,
                dump_path: None,
                report_id: None,
            },
        ];
        assert_eq!(match_event(&events, Some(1_768_478_400 + 120)), Some(0));
        assert_eq!(match_event(&events, Some(1_768_000_000)), None);
        assert_eq!(match_event(&events, None), None);
    }
}
