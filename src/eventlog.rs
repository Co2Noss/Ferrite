//! Local event log and reliability history reader with a plain-English
//! translator.
//!
//! The page reads recent Critical, Error, and Warning events from the System
//! and Application logs with the built-in `wevtutil.exe`, and recent
//! Reliability Monitor records and hourly stability scores through read-only
//! Windows Management Instrumentation (WMI) queries. Each entry gets a short
//! explanation: what happened, whether it matters, and what to try next.
//! Events without a dictionary entry are shown as untranslated instead of
//! being guessed. Everything stays on this PC; nothing is uploaded and no
//! event log or setting is changed. Parsing, filtering, and translation stay
//! pure and host-tested; the Windows queries are gated with `cfg(windows)`.

use crate::util::{clean_inline, short_timestamp, truncate_chars};

/// Most events kept after merging the System and Application logs.
pub const MAX_EVENTS: usize = 120;
/// Most problem records kept from Reliability Monitor.
pub const MAX_RELIABILITY_RECORDS: usize = 80;
/// Most hourly stability scores kept (about seven days).
pub const MAX_STABILITY_POINTS: usize = 168;

/// How much attention an event probably deserves, in plain words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventPriority {
    NeedsAttention,
    WorthChecking,
    UsuallyHarmless,
    Untranslated,
}

impl EventPriority {
    /// Filter order used by the page and by `priority_counts`.
    pub const ALL: [EventPriority; 4] = [
        EventPriority::NeedsAttention,
        EventPriority::WorthChecking,
        EventPriority::UsuallyHarmless,
        EventPriority::Untranslated,
    ];

    pub fn label(self) -> &'static str {
        match self {
            EventPriority::NeedsAttention => "Needs attention",
            EventPriority::WorthChecking => "Worth checking",
            EventPriority::UsuallyHarmless => "Usually harmless",
            EventPriority::Untranslated => "Not translated yet",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            EventPriority::NeedsAttention => {
                "Look at these first. They often point to a real problem."
            }
            EventPriority::WorthChecking => {
                "These can matter if they repeat or line up with a problem you noticed."
            }
            EventPriority::UsuallyHarmless => {
                "Routine noise on most PCs. Ignore these unless something is broken."
            }
            EventPriority::Untranslated => {
                "Ferrite has no plain-language note for these yet. They are often routine."
            }
        }
    }
}

fn priority_index(priority: EventPriority) -> usize {
    match priority {
        EventPriority::NeedsAttention => 0,
        EventPriority::WorthChecking => 1,
        EventPriority::UsuallyHarmless => 2,
        EventPriority::Untranslated => 3,
    }
}

/// The plain-English reading of one event or reliability record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EventExplanation {
    /// Short headline in everyday words.
    pub title: String,
    /// What Windows recorded.
    pub what: String,
    /// Why it matters, and when it does not.
    pub matters: String,
    /// What to try next.
    pub next_step: String,
    pub priority: EventPriority,
    /// False when Ferrite has no dictionary entry for this source and ID.
    pub known: bool,
}

/// One parsed event log entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogEvent {
    /// Log name passed to the parser, for example `System`.
    pub log: String,
    /// Unix seconds (UTC) when the event was written, when parsed.
    pub time_secs: Option<u64>,
    /// Raw `SystemTime` text from the event, for example
    /// `2026-12-21T23:50:30.5402941Z`.
    pub time_utc: String,
    /// Windows level: 1 Critical, 2 Error, 3 Warning, 4 Information, 0 Unknown.
    pub level: u8,
    pub event_id: u32,
    pub provider: String,
    pub record_id: u64,
    /// Named values from `EventData`, or leaf values from `UserData`.
    pub data: Vec<(String, String)>,
    /// Short one-line detail built from up to three data values.
    pub summary: String,
}

impl LogEvent {
    pub fn level_label(&self) -> &'static str {
        match self.level {
            1 => "Critical",
            2 => "Error",
            3 => "Warning",
            4 => "Information",
            _ => "Unknown",
        }
    }

    pub fn explanation(&self) -> EventExplanation {
        translate(&self.provider, self.event_id)
    }
}

/// One hourly Reliability Monitor stability score (0 = worst, 10 = best).
#[derive(Clone, Debug, PartialEq)]
pub struct StabilityPoint {
    pub time_secs: u64,
    pub index: f32,
}

/// One problem record from Reliability Monitor, already cleaned for display.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReliabilityRecord {
    pub time_secs: Option<u64>,
    /// Short UTC time for display, or `Time unknown`.
    pub time_utc: String,
    pub source: String,
    pub event_id: u32,
    pub logfile: String,
    pub message: String,
}

impl ReliabilityRecord {
    pub fn explanation(&self) -> EventExplanation {
        translate(&self.source, self.event_id)
    }
}

/// Everything the Event log and reliability page loads in one worker pass.
#[derive(Clone, Debug, Default)]
pub struct EventReport {
    pub events: Vec<LogEvent>,
    pub events_error: Option<String>,
    pub reliability: Vec<ReliabilityRecord>,
    pub reliability_error: Option<String>,
    pub stability: Vec<StabilityPoint>,
    pub stability_error: Option<String>,
}

fn explained(
    title: &str,
    what: &str,
    matters: &str,
    next_step: &str,
    priority: EventPriority,
) -> EventExplanation {
    EventExplanation {
        title: title.to_string(),
        what: what.to_string(),
        matters: matters.to_string(),
        next_step: next_step.to_string(),
        priority,
        known: true,
    }
}

fn unknown_explanation(provider: &str, event_id: u32) -> EventExplanation {
    let provider = provider.trim();
    let provider = if provider.is_empty() {
        "Unknown source"
    } else {
        provider
    };
    EventExplanation {
        title: format!("{provider} event {event_id}"),
        what: format!(
            "Windows logged event {event_id}, but Ferrite does not have a plain-language note for this source yet."
        ),
        matters: "It may be routine. Check the details below, and look closer if it repeats or lines up with a problem you noticed.".to_string(),
        next_step: "Search the web for the provider name and event ID, or share the event details with a support forum.".to_string(),
        priority: EventPriority::Untranslated,
        known: false,
    }
}

fn normalized_provider(provider: &str) -> String {
    let lower = provider.trim().to_ascii_lowercase();
    lower
        .strip_prefix("microsoft-windows-")
        .unwrap_or(&lower)
        .to_string()
}

/// Translate a provider name and event ID into plain English. Provider names
/// match without regard to case, and the common `Microsoft-Windows-` prefix
/// is optional. Unknown events return a clear "not translated yet" entry.
pub fn translate(provider: &str, event_id: u32) -> EventExplanation {
    use EventPriority::{NeedsAttention, UsuallyHarmless, WorthChecking};

    let key = normalized_provider(provider);
    let entry = match (key.as_str(), event_id) {
        ("kernel-power", 41) => Some(explained(
            "The PC did not shut down cleanly",
            "Windows started without a normal shutdown first. A power cut, a hard reset, or a crash can cause this.",
            "One record is common. Several can point to a failing power supply, overheating, or a driver crash.",
            "Note when it happens. If it repeats, check the power cable and battery, look for a BugCheck event at the same time, and update chipset and GPU drivers.",
            NeedsAttention,
        )),
        ("wer-systemerrorreporting", 1001) => Some(explained(
            "Windows crashed with a blue screen",
            "Windows saved a bug check record after a stop error (a blue screen).",
            "The stop code and dump show which part of Windows failed. Crash records often point to a driver or memory problem.",
            "Open the BSOD analyzer page to read the stop code and dump. Update recent drivers and run Windows Memory Diagnostic if it repeats.",
            NeedsAttention,
        )),
        ("whea-logger", 1) => Some(explained(
            "Hardware reported an error",
            "A hardware component reported a fatal error to Windows through the WHEA logger.",
            "Hardware errors can come from a failing part, overheating, or a firmware bug. They matter more when they repeat.",
            "Check temperatures, update BIOS/UEFI and chipset drivers, and reseat cables and memory if errors continue.",
            NeedsAttention,
        )),
        ("whea-logger", 17) => Some(explained(
            "A corrected hardware error was logged",
            "Windows corrected a hardware error, usually a memory or PCI Express error.",
            "Corrected errors are not always urgent, but a rising count can warn of failing hardware.",
            "Watch for repeats. Update firmware and open the event details to see which component reported the error.",
            WorthChecking,
        )),
        ("whea-logger", 18) => Some(explained(
            "A fatal hardware error was logged",
            "A hardware component reported an error Windows could not correct.",
            "This often means a failing part, a power problem, or a firmware issue.",
            "Check temperatures and power, update BIOS/UEFI and drivers, and test memory if it repeats.",
            NeedsAttention,
        )),
        ("whea-logger", 19) => Some(explained(
            "A corrected hardware error was logged",
            "A hardware component reported an error that Windows was able to correct.",
            "A single corrected error is usually harmless. Several can point to a part that is starting to fail.",
            "Watch for repeats. Update firmware and drivers, and check the component named in the event details.",
            WorthChecking,
        )),
        ("disk", 7) => Some(explained(
            "A disk block could not be read",
            "Windows could not read a block from the disk and retried the operation.",
            "One retry is often a hiccup. Repeated bad-block events can point to a failing drive or a bad cable.",
            "Back up important files and check the drive on the Disk tools page. Check cables if the event repeats.",
            WorthChecking,
        )),
        ("disk", 11) => Some(explained(
            "The disk controller reported an error",
            "Windows logged a controller error while talking to a disk.",
            "Controller errors can come from a loose cable, a failing drive, or a storage driver problem.",
            "Check the drive's cables and health on the Disk tools page. Update storage drivers and firmware if it repeats.",
            NeedsAttention,
        )),
        ("disk", 15) => Some(explained(
            "The disk device was not ready",
            "Windows tried to reach a disk while it was not ready, often during spin-up or a power state change.",
            "A single event is usually harmless. Repeats can point to a failing drive or a loose connection.",
            "If it repeats, check the drive's cables and health on the Disk tools page.",
            WorthChecking,
        )),
        ("disk", 51) => Some(explained(
            "Windows could not read paged memory from disk",
            "An error happened while Windows was reading paged memory from a disk.",
            "This can make apps freeze or crash, and it often points to a failing disk or cable.",
            "Back up important files, check drive health on the Disk tools page, and check cables and storage drivers.",
            NeedsAttention,
        )),
        ("disk", 52) => Some(explained(
            "A drive warned that it may fail soon",
            "The drive's own health check reported a predictive failure warning.",
            "A predictive failure warning can come before a drive stops working.",
            "Back up important files now, check the drive with the Disk tools page, and replace the drive if the warning returns.",
            NeedsAttention,
        )),
        ("disk", 53) => Some(explained(
            "The disk reported a controller error",
            "The storage driver logged a controller error for a disk.",
            "It can come from a bad cable, a failing drive, or a driver problem.",
            "Check drive health and cables. Update storage drivers if it repeats.",
            WorthChecking,
        )),
        ("disk", 153) => Some(explained(
            "A disk read or write was retried",
            "Windows retried an input/output (I/O) request to a disk.",
            "One retry is often a hiccup. Frequent retries can point to a failing drive or cable.",
            "Check the drive's health and cables on the Disk tools page if this repeats.",
            WorthChecking,
        )),
        ("ntfs", 55) => Some(explained(
            "The file system structure on a volume is damaged",
            "Windows found damage in the NTFS file system structure on a volume.",
            "File system damage can cause missing files or boot problems.",
            "Back up important files, then run chkdsk on that volume (for example chkdsk C: /scan as Administrator).",
            NeedsAttention,
        )),
        ("ntfs", 57) => Some(explained(
            "A file system error was detected on a volume",
            "NTFS logged an error on a volume. The event details show the volume and error status.",
            "It can follow a bad shutdown, a failing disk, or file system damage.",
            "If it repeats, back up your files and check the drive on the Disk tools page.",
            WorthChecking,
        )),
        ("ntfs", 98) => Some(explained(
            "The file system is waiting to run a repair",
            "Windows marked a volume's file system as needing a check.",
            "This usually comes after a bad shutdown or a disk error.",
            "Restart the PC so Windows can run the check, or run chkdsk on that volume.",
            WorthChecking,
        )),
        ("ntfs", 130) | ("ntfs", 140) => Some(explained(
            "The file system logged an error",
            "Windows logged an NTFS file system error. The event details list the volume and status code.",
            "One error can follow a bad shutdown. Repeats can mean a failing disk or damaged files.",
            "Back up important files and check the drive's health. Run chkdsk on the volume if it repeats.",
            WorthChecking,
        )),
        ("volmgr", 161) => Some(explained(
            "Windows could not create a crash dump",
            "Windows tried to write a memory dump after a crash and failed.",
            "Without a dump, the BSOD analyzer has less to work with. The cause can be a page file or disk problem.",
            "Make sure the system drive has free space and the page file is system managed. Check drive health on the Disk tools page.",
            WorthChecking,
        )),
        ("resource-exhaustion-detector", 2004) => Some(explained(
            "The PC ran low on virtual memory",
            "Windows found that committed memory (RAM plus the page file) was running low and logged a diagnosis.",
            "Low committed memory can slow apps or make them fail. It can come from too many open apps, a memory leak, or a small page file.",
            "Close apps you are not using, check which app keeps growing on the Processes page, and let Windows manage the page file.",
            WorthChecking,
        )),
        ("application error", 1000) => Some(explained(
            "An app crashed",
            "An app stopped working and Windows closed it.",
            "Most app crashes come from a bug in the app or its add-ons. Frequent crashes can point to a bad update or a driver.",
            "Update the app and open it again. If it repeats, check the event details for the faulting module, and update GPU and chipset drivers.",
            WorthChecking,
        )),
        ("application hang", 1002) => Some(explained(
            "An app stopped responding",
            "An app stopped answering Windows for a while and was closed or recovered.",
            "A hang can come from a busy add-on, a failing disk, or a driver problem.",
            "Restart the app and update it. If one app hangs often, check its add-ons and repair it.",
            WorthChecking,
        )),
        ("windows error reporting", 1001) => Some(explained(
            "Windows Error Reporting saved a crash report",
            "A crash report was recorded after an app or Windows component failed.",
            "The report itself is informational. The event that caused it matters more.",
            "Look for an Application Error or BugCheck event near the same time.",
            UsuallyHarmless,
        )),
        (".net runtime", 1026) => Some(explained(
            "A .NET app crashed",
            "A .NET Framework app stopped with an unhandled error.",
            "The details can name the app and the failing method. It is often an app or add-in bug.",
            "Update the app. If it repeats, check the event details and try repairing the app or .NET Framework.",
            WorthChecking,
        )),
        ("display", 4101) => Some(explained(
            "The display driver stopped responding and recovered",
            "The graphics driver stopped answering Windows, and Windows restarted it.",
            "One event is common. Repeats can cause black screens or stutter and often point to a driver, heat, or a setting.",
            "Update or roll back the GPU driver, check temperatures, and undo any overclocking.",
            WorthChecking,
        )),
        ("service control manager", 7000) => Some(explained(
            "A service failed to start",
            "Windows tried to start a service and it did not start.",
            "Some services are optional. A failed service can explain a feature that does not work.",
            "Open the event details for the service name, then update or repair the app that installed it.",
            UsuallyHarmless,
        )),
        ("service control manager", 7001) => Some(explained(
            "A service depended on another service that did not start",
            "Windows tried to start a service, but a service it needs did not start first.",
            "This often follows another service failure and is usually harmless on its own.",
            "Find the first service error near the same time and check that service's app or driver.",
            UsuallyHarmless,
        )),
        ("service control manager", 7023) => Some(explained(
            "A service stopped with an error",
            "A service ended and Windows logged an error.",
            "If the service belongs to an app or device you use, that feature may be affected.",
            "Restart the PC and check the service name in the details. If it repeats, repair the app or update its driver.",
            WorthChecking,
        )),
        ("service control manager", 7024) => Some(explained(
            "A service stopped with a service-specific error",
            "A service ended with an error code from the service itself.",
            "It can be a normal stop or a sign that the service's app or driver has a problem.",
            "Check the service name and error code in the details. Update or repair the app that owns it if it repeats.",
            WorthChecking,
        )),
        ("service control manager", 7031) | ("service control manager", 7034) => Some(explained(
            "A service stopped unexpectedly",
            "A service closed without warning. Windows restarted it or will try again.",
            "This often follows a crash in the service. If it is a network or audio service, you may notice it.",
            "Look for an Application Error near the same time, and update the app or driver that owns the service.",
            WorthChecking,
        )),
        ("service control manager", 7043) => Some(explained(
            "A service did not shut down cleanly",
            "A service did not stop in time when Windows shut down.",
            "It is common after a slow shutdown or an update.",
            "Ignore a single event. If shutdowns are slow or this repeats, update the service's app or driver.",
            UsuallyHarmless,
        )),
        ("distributedcom", 10016) => Some(explained(
            "A DCOM component was denied permission",
            "An app or Windows component asked to start a COM component, and Windows denied the permission request.",
            "This is one of the most common Windows event log entries. Microsoft says it is usually safe to ignore.",
            "Ignore it unless an app is failing. Do not take ownership of Windows components to silence it.",
            UsuallyHarmless,
        )),
        ("distributedcom", 10010) => Some(explained(
            "A DCOM server did not register in time",
            "A COM component did not register with Windows within the allowed time.",
            "It is usually harmless and most often comes from Windows' own components.",
            "Ignore it unless an app fails at the same time.",
            UsuallyHarmless,
        )),
        ("distributedcom", 10029) => Some(explained(
            "A DCOM component reported a problem",
            "Windows logged an activation or registration problem with a COM component.",
            "DCOM events are common and usually harmless, mostly from Windows apps and background services.",
            "Ignore it unless a specific app or capture feature fails at the same time.",
            UsuallyHarmless,
        )),
        ("windowsupdateclient", 19) => Some(explained(
            "Windows Update installed an update",
            "Windows installed an update successfully.",
            "This is an informational record. It matters only if an update breaks something.",
            "Nothing to do. If a feature broke right after, check Installed updates and roll back if needed.",
            UsuallyHarmless,
        )),
        ("windowsupdateclient", 20) => Some(explained(
            "Windows Update could not install an update",
            "An update failed to install. The event details include the update name and error code.",
            "Failed updates can leave a security fix missing or retry in the background.",
            "Run Windows Update again and check free disk space. If it keeps failing, note the error code from the details.",
            WorthChecking,
        )),
        ("windowsupdateclient", 43) => Some(explained(
            "Windows Update failed to finish installing updates",
            "Windows Update started an install, and one or more updates did not finish.",
            "It can be a pending restart, a missing prerequisite, or a disk space problem.",
            "Restart the PC, check free disk space, and run Windows Update again.",
            WorthChecking,
        )),
        ("eventlog", 6008) => Some(explained(
            "The PC shut down unexpectedly",
            "Windows logged that the previous shutdown was not planned.",
            "A power cut, a hard reset, or a crash causes this. It often appears with Kernel-Power 41.",
            "If it repeats, check the power cable and battery, and look for a BugCheck event at the same time.",
            NeedsAttention,
        )),
        ("msiinstaller", 1034) => Some(explained(
            "Windows Installer removed a product",
            "The Windows Installer service removed a product's registration during an uninstall or repair.",
            "This is a normal install record and does not usually mean something is broken.",
            "Nothing to do.",
            UsuallyHarmless,
        )),
        ("time-service", 35) => Some(explained(
            "The Windows Time service received a time sample",
            "The Windows Time service got a time sample from a time source. This is a success record.",
            "It is informational and does not point to a problem.",
            "Nothing to do.",
            UsuallyHarmless,
        )),
        ("time-service", 37) => Some(explained(
            "The Windows Time service synchronized the clock",
            "Windows synchronized the system clock with a time source. This is a success record.",
            "It is informational and does not point to a problem.",
            "Nothing to do.",
            UsuallyHarmless,
        )),
        ("time-service", 36) | ("time-service", 46) | ("time-service", 47) => Some(explained(
            "Windows could not sync the system clock",
            "The Windows Time service failed to reach a time server or logged a sync problem.",
            "A wrong clock can break sign-in and security certificates. Laptops that are offline often log this.",
            "Connect to the internet and check Settings > Time & language > Date & time. If it repeats, check the time server setting.",
            UsuallyHarmless,
        )),
        ("time-service", 129) => Some(explained(
            "Windows could not find a domain time source",
            "The Windows Time service ran into a discovery error and could not set up a domain peer as its time source.",
            "Domain-joined PCs need a reachable domain controller or time source. This usually points to a network or DNS problem.",
            "Check that the PC can reach the domain network and that DNS works. If the clock is wrong, sync it from Settings > Time & language > Date & time.",
            WorthChecking,
        )),
        ("schannel", 36888) => Some(explained(
            "A secure connection handshake failed",
            "A TLS (secure connection) handshake failed, often when an app or browser contacted a server.",
            "It is common on the internet and rarely means your PC is unsafe.",
            "Ignore it unless a specific app or web site cannot connect. Then update the app and check the system date and time.",
            UsuallyHarmless,
        )),
        ("kernel-processor-power", 35) | ("kernel-processor-power", 37) => Some(explained(
            "The firmware is limiting the processor speed",
            "The processor's firmware (BIOS/UEFI) is holding the CPU below its normal speed.",
            "This can slow the PC down. It may be caused by a power setting, overheating, or a firmware bug.",
            "Check that the PC is not overheating, use a balanced or high performance power plan, and update BIOS/UEFI.",
            WorthChecking,
        )),
        ("dns-client", 1014) => Some(explained(
            "Windows could not reach a DNS server",
            "Windows could not contact a DNS server to turn a web site name into an IP address.",
            "The cause is usually a brief internet drop, a VPN, or a DNS setting. One event is common.",
            "Check your internet connection. If web sites fail to load, run Flush DNS on the Network page and check your DNS settings.",
            UsuallyHarmless,
        )),
        _ => None,
    };
    entry.unwrap_or_else(|| unknown_explanation(provider, event_id))
}

// ---------------------------------------------------------------------------
// XML parsing (pure)
// ---------------------------------------------------------------------------

fn decode_xml_entity(entity: &str) -> Option<char> {
    match entity {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ => {
            let hex = entity
                .strip_prefix("#x")
                .or_else(|| entity.strip_prefix("#X"));
            if let Some(hex) = hex {
                return u32::from_str_radix(hex, 16).ok().and_then(char::from_u32);
            }
            let decimal = entity.strip_prefix('#')?;
            decimal.parse::<u32>().ok().and_then(char::from_u32)
        }
    }
}

fn xml_unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(position) = rest.find('&') {
        out.push_str(&rest[..position]);
        let after = &rest[position + 1..];
        if let Some(end) = after.find(';').filter(|end| *end <= 16) {
            let entity = &after[..end];
            match decode_xml_entity(entity) {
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

/// Remove control characters and collapse runs of whitespace.
fn clean_value(text: &str) -> String {
    let decoded = xml_unescape(text);
    let mut spaced = String::with_capacity(decoded.len());
    for ch in decoded.chars() {
        if ch == '\t' || ch == '\n' || ch == '\r' {
            spaced.push(' ');
        } else if !ch.is_control() {
            spaced.push(ch);
        }
    }
    clean_inline(&spaced)
}

fn find_open_tag(block: &str, name: &str) -> Option<usize> {
    let needle = format!("<{name}");
    let mut search = 0usize;
    while let Some(offset) = block[search..].find(&needle) {
        let start = search + offset;
        let after = start + needle.len();
        match block.as_bytes().get(after) {
            Some(b' ') | Some(b'\t') | Some(b'\r') | Some(b'\n') | Some(b'>') | Some(b'/') | None => {
                return Some(start)
            }
            _ => {}
        }
        search = after;
    }
    None
}

/// Return the inside of an element's opening tag (between `<Name` and `>`).
fn open_tag<'a>(block: &'a str, name: &str) -> Option<&'a str> {
    let start = find_open_tag(block, name)?;
    let tail = &block[start + 1 + name.len()..];
    let end = tail.find('>')?;
    Some(&tail[..end])
}

fn attr_value<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let lower = tag.to_ascii_lowercase();
    let needle = name.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut search = 0usize;
    while let Some(offset) = lower[search..].find(&needle) {
        let start = search + offset;
        let end = start + needle.len();
        let word_byte = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-';
        let before_ok = start == 0 || !word_byte(bytes[start - 1]);
        let after_ok = end >= bytes.len() || !word_byte(bytes[end]);
        if before_ok && after_ok {
            let rest = tag[end..].trim_start();
            if let Some(after_eq) = rest.strip_prefix('=') {
                let after_eq = after_eq.trim_start();
                if let Some(quote) = after_eq.chars().next().filter(|c| *c == '"' || *c == '\'') {
                    let value = &after_eq[1..];
                    let close = value.find(quote)?;
                    return Some(&value[..close]);
                }
            }
        }
        search = end;
        if search >= lower.len() {
            break;
        }
    }
    None
}

fn element_text(block: &str, name: &str) -> Option<String> {
    let start = find_open_tag(block, name)?;
    let tail = &block[start + 1 + name.len()..];
    let open_end = tail.find('>')?;
    let open = &tail[..open_end];
    if open.trim_end().ends_with('/') {
        return None;
    }
    let after = &tail[open_end + 1..];
    let closing = format!("</{name}>");
    let close = after.find(&closing)?;
    let value = after[..close].trim();
    if value.is_empty() {
        None
    } else {
        Some(xml_unescape(value))
    }
}

fn event_blocks(xml: &str) -> Vec<&str> {
    let mut blocks = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find("<Event") {
        let after_name = start + "<Event".len();
        match rest.as_bytes().get(after_name) {
            Some(b' ') | Some(b'>') | Some(b'\t') | Some(b'\r') | Some(b'\n') => {}
            _ => {
                rest = &rest[after_name..];
                continue;
            }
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

fn parse_event_data(block: &str) -> Vec<(String, String)> {
    let mut data = Vec::new();
    let mut search = 0usize;
    let mut unnamed = 0usize;
    while let Some(relative) = find_open_tag(&block[search..], "Data") {
        let start = search + relative;
        let tail = &block[start + "<Data".len()..];
        let Some(open_end) = tail.find('>') else {
            break;
        };
        let open = &tail[..open_end];
        let self_closing = open.trim_end().ends_with('/');
        let after = &tail[open_end + 1..];
        let (raw_value, consumed) = if self_closing {
            ("", open_end + 1)
        } else if let Some(close) = after.find("</Data>") {
            (
                &after[..close],
                open_end + 1 + close + "</Data>".len(),
            )
        } else {
            break;
        };
        let name = attr_value(open, "Name")
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| {
                unnamed += 1;
                format!("Data {unnamed}")
            });
        let value = clean_value(raw_value);
        if !value.is_empty() {
            data.push((name, value));
        }
        search = start + "<Data".len() + consumed;
        if search >= block.len() {
            break;
        }
    }
    data
}

fn parse_user_data(block: &str) -> Vec<(String, String)> {
    let Some(start) = find_open_tag(block, "UserData") else {
        return Vec::new();
    };
    let tail = &block[start..];
    let Some(open_end) = tail.find('>') else {
        return Vec::new();
    };
    let Some(close) = tail.find("</UserData>") else {
        return Vec::new();
    };
    if close <= open_end + 1 {
        return Vec::new();
    }
    let inner = &tail[open_end + 1..close];
    let mut pairs = Vec::new();
    let mut cursor = 0usize;
    while let Some(relative) = inner[cursor..].find('<') {
        let tag_start = cursor + relative;
        let after = &inner[tag_start + 1..];
        let Some(first) = after.chars().next() else {
            break;
        };
        if first == '/' || first == '?' || first == '!' {
            cursor = tag_start + 1;
            continue;
        }
        let name_len = after
            .bytes()
            .take_while(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b':' | b'.')
            })
            .count();
        if name_len == 0 {
            cursor = tag_start + 1;
            continue;
        }
        let Some(open_rel) = after.find('>') else {
            break;
        };
        let name = &after[..name_len];
        let open = &after[..open_rel];
        let value_start = tag_start + 1 + open_rel + 1;
        if open.trim_end().ends_with('/') {
            cursor = value_start;
            continue;
        }
        let closing = format!("</{name}>");
        let Some(close_rel) = inner[value_start..].find(&closing) else {
            cursor = value_start;
            continue;
        };
        let raw = &inner[value_start..value_start + close_rel];
        cursor = value_start + close_rel + closing.len();
        if raw.contains('<') {
            // This element wraps other elements (for example an EventXML
            // container). Read its children instead of skipping them.
            cursor = value_start;
            continue;
        }
        let value = clean_value(raw);
        if !value.is_empty() {
            pairs.push((name.to_string(), value));
        }
        if pairs.len() >= 12 || cursor >= inner.len() {
            break;
        }
    }
    pairs
}

fn build_summary(data: &[(String, String)]) -> String {
    if data.is_empty() {
        return String::new();
    }
    let parts: Vec<String> = data
        .iter()
        .take(3)
        .map(|(name, value)| format!("{name}: {value}"))
        .collect();
    truncate_chars(&clean_inline(&parts.join(" · ")), 160)
}

/// Parse `wevtutil qe ... /f:xml` output into events. Non-event text and blocks
/// without an Event ID are skipped. Missing fields stay empty or default.
pub fn parse_event_xml(xml: &str, log_name: &str) -> Vec<LogEvent> {
    let mut events = Vec::new();
    for block in event_blocks(xml) {
        let Some(event_id) = element_text(block, "EventID").and_then(|text| text.trim().parse::<u32>().ok())
        else {
            continue;
        };
        let provider = open_tag(block, "Provider")
            .and_then(|tag| attr_value(tag, "Name"))
            .map(clean_value)
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "Unknown source".to_string());
        let time_utc = open_tag(block, "TimeCreated")
            .and_then(|tag| attr_value(tag, "SystemTime"))
            .map(|text| text.trim().to_string())
            .unwrap_or_default();
        let time_secs = crate::util::parse_iso_utc_secs(&time_utc);
        let level = element_text(block, "Level")
            .and_then(|text| text.trim().parse::<u8>().ok())
            .unwrap_or(0);
        let record_id = element_text(block, "EventRecordID")
            .and_then(|text| text.trim().parse::<u64>().ok())
            .unwrap_or(0);
        let mut data = parse_event_data(block);
        if data.is_empty() {
            data = parse_user_data(block);
        }
        let summary = build_summary(&data);
        events.push(LogEvent {
            log: log_name.to_string(),
            time_secs,
            time_utc,
            level,
            event_id,
            provider,
            record_id,
            data,
            summary,
        });
    }
    events
}

/// Sort events newest first, with entries that have no time at the end.
pub fn sort_events(events: &mut [LogEvent]) {
    events.sort_by(|a, b| {
        b.time_secs
            .cmp(&a.time_secs)
            .then_with(|| b.record_id.cmp(&a.record_id))
    });
}

/// Count events in `EventPriority::ALL` order.
pub fn priority_counts(events: &[LogEvent]) -> [usize; 4] {
    let mut counts = [0usize; 4];
    for event in events {
        let index = priority_index(event.explanation().priority);
        counts[index] += 1;
    }
    counts
}

/// Pick the events to show from the candidates read from both logs. Events
/// that need attention come first, then worth checking, then not translated
/// yet, then usually harmless. Busy routine noise (for example DCOM errors)
/// therefore cannot push real problems out. Within each group the newest
/// events win, and the final list is newest first.
pub fn select_events(mut candidates: Vec<LogEvent>) -> Vec<LogEvent> {
    fn rank(event: &LogEvent) -> u8 {
        match event.explanation().priority {
            EventPriority::NeedsAttention => 0,
            EventPriority::WorthChecking => 1,
            EventPriority::Untranslated => 2,
            EventPriority::UsuallyHarmless => 3,
        }
    }
    sort_events(&mut candidates);
    let mut ranked: Vec<(u8, LogEvent)> = candidates
        .into_iter()
        .map(|event| (rank(&event), event))
        .collect();
    // Stable sort keeps the newest-first order inside each rank.
    ranked.sort_by_key(|(rank, _)| *rank);
    ranked.truncate(MAX_EVENTS);
    let mut events: Vec<LogEvent> = ranked.into_iter().map(|(_, event)| event).collect();
    sort_events(&mut events);
    events
}

fn is_reliability_noise(message: &str) -> bool {
    let lower = message.trim_start().to_ascii_lowercase();
    lower.starts_with("installation successful")
        || lower.starts_with("windows installer installed")
        || lower.starts_with("windows installer removed")
        || lower.starts_with("windows installer reconfigured")
}

/// Keep recent reliability records that are worth reading: skip successful
/// install chatter, keep known problems, and keep untranslated records so a
/// new failure type is not hidden.
fn keep_reliability_record(source: &str, event_id: u32, message: &str) -> bool {
    if message.trim().is_empty() || is_reliability_noise(message) {
        return false;
    }
    let explanation = translate(source, event_id);
    if !explanation.known {
        return true;
    }
    explanation.priority != EventPriority::UsuallyHarmless
}

// ---------------------------------------------------------------------------
// Windows queries
// ---------------------------------------------------------------------------

/// Load events, reliability records, and stability scores. Runs on a
/// background thread; every query is read-only.
#[cfg(windows)]
pub fn load_report() -> EventReport {
    let mut candidates = Vec::new();
    let mut log_errors = Vec::new();
    for log in ["System", "Application"] {
        match query_log(log) {
            Ok(mut list) => candidates.append(&mut list),
            Err(message) => log_errors.push(format!("{log} log: {message}")),
        }
    }
    let events = select_events(candidates);

    let ((reliability, reliability_error), (stability, stability_error)) =
        load_reliability_and_stability();

    EventReport {
        events,
        events_error: if log_errors.is_empty() {
            None
        } else {
            Some(log_errors.join(" "))
        },
        reliability,
        reliability_error,
        stability,
        stability_error,
    }
}

/// Non-Windows builds cannot read Windows event logs or reliability data.
#[cfg(not(windows))]
pub fn load_report() -> EventReport {
    let message = "Event logs and reliability history are only available on Windows.".to_string();
    EventReport {
        events_error: Some(message.clone()),
        reliability_error: Some(message.clone()),
        stability_error: Some(message),
        ..EventReport::default()
    }
}

#[cfg(windows)]
fn spawn_reader<R: std::io::Read + Send + 'static>(
    mut reader: R,
    limit: usize,
) -> std::sync::mpsc::Receiver<Vec<u8>> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut out = Vec::new();
        let mut buf = [0u8; 8192];
        loop {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let room = limit.saturating_sub(out.len());
                    if room == 0 {
                        break;
                    }
                    out.extend_from_slice(&buf[..n.min(room)]);
                }
            }
        }
        let _ = tx.send(out);
    });
    rx
}

#[cfg(windows)]
fn query_events(log: &str, xpath: &str, max: usize) -> Result<Vec<LogEvent>, String> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const TIMEOUT: Duration = Duration::from_secs(20);
    const CAPTURE_LIMIT: usize = 8 * 1024 * 1024;
    let tool = crate::winutil::system32_dir().join("wevtutil.exe");
    if !tool.is_file() {
        return Err("Windows Event Log tool (wevtutil.exe) was not found.".to_string());
    }
    let count = format!("/c:{max}");
    let mut child = Command::new(&tool)
        .args(["qe", log, xpath, count.as_str(), "/rd:true", "/f:xml"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|error| format!("Could not start wevtutil.exe: {error}"))?;
    let stdout_rx = child
        .stdout
        .take()
        .map(|stdout| spawn_reader(stdout, CAPTURE_LIMIT));
    let stderr_rx = child
        .stderr
        .take()
        .map(|stderr| spawn_reader(stderr, 64 * 1024));
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if started.elapsed() > TIMEOUT {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!(
                        "The {log} event log did not answer within 20 seconds and the query was stopped."
                    ));
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "Could not wait for the {log} event log query: {error}"
                ));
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
    if !status.success() {
        let stderr = stderr.trim().to_string();
        let stdout = stdout.trim().to_string();
        let message = if !stderr.is_empty() { stderr } else { stdout };
        if message.to_lowercase().contains("no events") {
            return Ok(Vec::new());
        }
        return Err(if message.is_empty() {
            format!("The {log} event log could not be read.")
        } else {
            message
        });
    }
    let mut events = parse_event_xml(&stdout, log);
    sort_events(&mut events);
    events.truncate(max);
    Ok(events)
}

/// Read more candidates than are shown so the priority selection can keep real
/// problems ahead of high-volume routine errors and warnings.
#[cfg(windows)]
fn query_log(log: &str) -> Result<Vec<LogEvent>, String> {
    const CANDIDATE_LIMIT: usize = MAX_EVENTS * 2;
    let mut events = query_events(log, "/q:*[System[(Level=1 or Level=2)]]", CANDIDATE_LIMIT)?;
    if let Ok(mut warnings) = query_events(log, "/q:*[System[(Level=3)]]", CANDIDATE_LIMIT) {
        events.append(&mut warnings);
    }
    Ok(events)
}

#[cfg(windows)]
type ReliabilityLoad = (
    (Vec<ReliabilityRecord>, Option<String>),
    (Vec<StabilityPoint>, Option<String>),
);

#[cfg(windows)]
fn load_reliability_and_stability() -> ReliabilityLoad {
    use crate::wmiutil;
    use std::time::Duration;

    let Some(_com) = wmiutil::init_com() else {
        let message =
            "Windows Management Instrumentation could not start. Reliability history is unavailable."
                .to_string();
        return (
            (Vec::new(), Some(message.clone())),
            (Vec::new(), Some(message)),
        );
    };
    let Some(services) = wmiutil::connect_wmi(r"ROOT\CIMV2") else {
        let message = "Could not connect to Windows Management Instrumentation. Reliability history is unavailable.".to_string();
        return (
            (Vec::new(), Some(message.clone())),
            (Vec::new(), Some(message)),
        );
    };
    let timeout = Duration::from_secs(15);

    let (records, records_error) = match wmiutil::query_objects(
        &services,
        "SELECT SourceName, EventIdentifier, TimeGenerated, Logfile, ProductName, Message FROM Win32_ReliabilityRecords",
        1000,
        timeout,
    ) {
        Ok(objects) => {
            let mut records = Vec::new();
            for object in &objects {
                let source = wmiutil::text(object, "SourceName")
                    .unwrap_or_else(|| "Unknown source".to_string());
                let event_id = wmiutil::u32_value(object, "EventIdentifier").unwrap_or(0);
                let Some(raw_message) = wmiutil::text(object, "Message") else {
                    continue;
                };
                let message = clean_inline(&raw_message);
                if !keep_reliability_record(&source, event_id, &message) {
                    continue;
                }
                let time_secs = wmiutil::timestamp_secs(object, "TimeGenerated");
                let time_utc = time_secs
                    .map(short_timestamp)
                    .unwrap_or_else(|| "Time unknown".to_string());
                let logfile = wmiutil::text(object, "Logfile").unwrap_or_default();
                records.push(ReliabilityRecord {
                    time_secs,
                    time_utc,
                    source,
                    event_id,
                    logfile,
                    message: truncate_chars(&message, 400),
                });
            }
            records.sort_by(|a, b| {
                b.time_secs
                    .cmp(&a.time_secs)
                    .then_with(|| a.source.cmp(&b.source))
            });
            records.truncate(MAX_RELIABILITY_RECORDS);
            (records, None)
        }
        Err(error) => (Vec::new(), Some(error)),
    };

    let (stability, stability_error) = match wmiutil::query_objects(
        &services,
        "SELECT TimeGenerated, SystemStabilityIndex FROM Win32_ReliabilityStabilityMetrics",
        2000,
        timeout,
    ) {
        Ok(objects) => {
            let mut points: Vec<StabilityPoint> = objects
                .iter()
                .filter_map(|object| {
                    let time_secs = wmiutil::timestamp_secs(object, "TimeGenerated")?;
                    let index = wmiutil::f64_value(object, "SystemStabilityIndex")?;
                    if !index.is_finite() || !(0.0..=10.0).contains(&index) {
                        return None;
                    }
                    Some(StabilityPoint {
                        time_secs,
                        index: index as f32,
                    })
                })
                .collect();
            points.sort_by_key(|point| point.time_secs);
            if points.len() > MAX_STABILITY_POINTS {
                let drop_count = points.len() - MAX_STABILITY_POINTS;
                points.drain(..drop_count);
            }
            (points, None)
        }
        Err(error) => (Vec::new(), Some(error)),
    };

    ((records, records_error), (stability, stability_error))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_event() -> LogEvent {
        LogEvent {
            log: "System".to_string(),
            time_secs: Some(1_797_780_645),
            time_utc: "2026-12-20T15:30:45.0000000Z".to_string(),
            level: 2,
            event_id: 7,
            provider: "disk".to_string(),
            record_id: 42,
            data: vec![("param1".to_string(), "\\Device\\Harddisk0".to_string())],
            summary: "param1: \\Device\\Harddisk0".to_string(),
        }
    }

    #[test]
    fn translates_common_events_with_plain_answers() {
        let power = translate("Microsoft-Windows-Kernel-Power", 41);
        assert!(power.known);
        assert_eq!(power.priority, EventPriority::NeedsAttention);
        assert!(power.title.to_lowercase().contains("shut down"));

        let dcom = translate("Microsoft-Windows-DistributedCOM", 10016);
        assert!(dcom.known);
        assert_eq!(dcom.priority, EventPriority::UsuallyHarmless);

        let dcom_short = translate("DistributedCOM", 10016);
        assert_eq!(dcom_short, dcom);

        let disk = translate("disk", 7);
        assert!(disk.known);
        assert_eq!(disk.priority, EventPriority::WorthChecking);

        let crash = translate("Application Error", 1000);
        assert!(crash.known);
        assert_eq!(crash.priority, EventPriority::WorthChecking);

        let shutdown = translate("EventLog", 6008);
        assert!(shutdown.known);
        assert_eq!(shutdown.priority, EventPriority::NeedsAttention);

        let update = translate("Microsoft-Windows-WindowsUpdateClient", 20);
        assert!(update.known);
        assert_eq!(update.priority, EventPriority::WorthChecking);

        // Provider matching ignores case and surrounding whitespace.
        let upper = translate("  MICROSOFT-WINDOWS-KERNEL-POWER ", 41);
        assert_eq!(upper, power);
    }

    #[test]
    fn every_dictionary_entry_has_text_and_matching_source() {
        let entries: &[(&str, &[u32])] = &[
            ("Microsoft-Windows-Kernel-Power", &[41]),
            ("Microsoft-Windows-WER-SystemErrorReporting", &[1001]),
            ("Microsoft-Windows-WHEA-Logger", &[1, 17, 18, 19]),
            ("disk", &[7, 11, 15, 51, 52, 53, 153]),
            ("Ntfs", &[55, 57, 98, 130, 140]),
            ("volmgr", &[161]),
            ("Microsoft-Windows-Resource-Exhaustion-Detector", &[2004]),
            ("Application Error", &[1000]),
            ("Application Hang", &[1002]),
            ("Windows Error Reporting", &[1001]),
            (".NET Runtime", &[1026]),
            ("Display", &[4101]),
            (
                "Service Control Manager",
                &[7000, 7001, 7023, 7024, 7031, 7034, 7043],
            ),
            ("Microsoft-Windows-DistributedCOM", &[10016, 10010, 10029]),
            ("Microsoft-Windows-WindowsUpdateClient", &[19, 20, 43]),
            ("EventLog", &[6008]),
            ("MsiInstaller", &[1034]),
            (
                "Microsoft-Windows-Time-Service",
                &[35, 36, 37, 46, 47, 129],
            ),
            ("Schannel", &[36888]),
            ("Microsoft-Windows-Kernel-Processor-Power", &[35, 37]),
            ("Microsoft-Windows-DNS-Client", &[1014]),
        ];
        for (provider, ids) in entries {
            for id in *ids {
                let explanation = translate(provider, *id);
                assert!(explanation.known, "{provider} {id} should be known");
                assert_ne!(explanation.priority, EventPriority::Untranslated);
                assert!(!explanation.title.trim().is_empty());
                assert!(!explanation.what.trim().is_empty());
                assert!(!explanation.matters.trim().is_empty());
                assert!(!explanation.next_step.trim().is_empty());
                assert!(explanation.title.chars().count() <= 80);
            }
        }
        // An ID that is not in the table stays honest even for a known source.
        assert!(!translate("disk", 9999).known);
        assert!(!translate("", 0).known);
    }

    #[test]
    fn unknown_events_are_not_guessed() {
        let unknown = translate("Contoso-Tool", 9999);
        assert!(!unknown.known);
        assert_eq!(unknown.priority, EventPriority::Untranslated);
        assert!(unknown.title.contains("Contoso-Tool"));
        assert!(unknown.title.contains("9999"));
        assert!(!unknown.what.trim().is_empty());
        assert!(!unknown.matters.trim().is_empty());
        assert!(!unknown.next_step.trim().is_empty());

        let no_provider = translate("   ", 12);
        assert!(!no_provider.known);
        assert!(no_provider.title.contains("Unknown source"));
        assert!(no_provider.title.contains("12"));
    }

    #[test]
    fn priorities_have_labels_and_hints() {
        for priority in EventPriority::ALL {
            assert!(!priority.label().trim().is_empty());
            assert!(!priority.hint().trim().is_empty());
        }
        assert_eq!(EventPriority::ALL.len(), 4);
    }

    #[test]
    fn parses_event_xml_with_entities_and_unnamed_data() {
        let xml = r#"<?xml version="1.0"?>
<Events>
<Event xmlns='http://schemas.microsoft.com/win/2004/08/events/event'><System><Provider Name='Microsoft-Windows-WindowsUpdateClient' Guid='{1}'/><EventID Qualifiers='0'>20</EventID><Level>2</Level><TimeCreated SystemTime='2026-12-20T19:09:58.1234567Z'/><EventRecordID>57226</EventRecordID><Channel>System</Channel></System><EventData><Data Name='UpdateTitle'>Security &amp; fixes &lt;KB123&gt;</Data><Data Name='ErrorCode'>0x80073D02</Data><Data>plain &#x41; value</Data><Data Name='Empty'></Data><Data Name='SelfClosed'/></EventData></Event>
<Event><System><Provider Name='Custom-Source'/><EventID>77</EventID><Level>3</Level><TimeCreated SystemTime='2026-12-19T08:00:00Z'/></System><EventData><Data Name='a'>first</Data></EventData></Event>
</Events>"#;
        let events = parse_event_xml(xml, "System");
        assert_eq!(events.len(), 2);

        let first = &events[0];
        assert_eq!(first.log, "System");
        assert_eq!(first.provider, "Microsoft-Windows-WindowsUpdateClient");
        assert_eq!(first.event_id, 20);
        assert_eq!(first.level, 2);
        assert_eq!(first.level_label(), "Error");
        assert_eq!(first.record_id, 57226);
        assert_eq!(first.time_secs, Some(1_797_793_798));
        assert_eq!(first.time_utc, "2026-12-20T19:09:58.1234567Z");
        assert_eq!(first.data.len(), 3);
        assert_eq!(first.data[0], ("UpdateTitle".to_string(), "Security & fixes <KB123>".to_string()));
        assert_eq!(first.data[1], ("ErrorCode".to_string(), "0x80073D02".to_string()));
        assert_eq!(first.data[2], ("Data 1".to_string(), "plain A value".to_string()));
        assert_eq!(first.summary, "UpdateTitle: Security & fixes <KB123> · ErrorCode: 0x80073D02 · Data 1: plain A value");

        let second = &events[1];
        assert_eq!(second.event_id, 77);
        assert_eq!(second.level_label(), "Warning");
        assert_eq!(second.record_id, 0);
        assert_eq!(second.data, vec![("a".to_string(), "first".to_string())]);
    }

    #[test]
    fn parses_user_data_and_skips_junk() {
        let xml = r#"not xml at all
<Event><System><Provider Name='Microsoft-Windows-Foo'/><EventID>5</EventID><Level>3</Level></System><UserData><EventXML xmlns='urn:test'><param1>hello &amp; bye</param1><param2>second</param2></EventXML></UserData></Event>
<Event><System><Provider Name='No-Id'/></System></Event>
<Event><System><Provider Name='Broken'/><EventID>8</EventID>"#;
        let events = parse_event_xml(xml, "Application");
        assert_eq!(events.len(), 1);
        let event = &events[0];
        assert_eq!(event.log, "Application");
        assert_eq!(event.provider, "Microsoft-Windows-Foo");
        assert_eq!(event.event_id, 5);
        assert_eq!(event.level_label(), "Warning");
        assert_eq!(
            event.data,
            vec![
                ("param1".to_string(), "hello & bye".to_string()),
                ("param2".to_string(), "second".to_string())
            ]
        );
        assert_eq!(event.summary, "param1: hello & bye · param2: second");
        assert_eq!(event.explanation().priority, EventPriority::Untranslated);

        // Missing fields never panic.
        let minimal = parse_event_xml("<Event><System><EventID>1</EventID></System></Event>", "System");
        assert_eq!(minimal.len(), 1);
        assert_eq!(minimal[0].provider, "Unknown source");
        assert_eq!(minimal[0].time_secs, None);
        assert_eq!(minimal[0].level_label(), "Unknown");
        assert!(minimal[0].data.is_empty());
        assert!(minimal[0].summary.is_empty());
    }

    #[test]
    fn sorts_events_newest_first_and_counts_priorities() {
        let mut older = sample_event();
        older.time_secs = Some(1_000);
        older.record_id = 9;
        let mut newer = sample_event();
        newer.time_secs = Some(2_000);
        newer.record_id = 3;
        newer.provider = "Microsoft-Windows-Kernel-Power".to_string();
        newer.event_id = 41;
        let mut undated = sample_event();
        undated.time_secs = None;
        undated.record_id = 0;
        undated.provider = "Contoso-Tool".to_string();
        undated.event_id = 9999;
        let mut same_time = sample_event();
        same_time.time_secs = Some(2_000);
        same_time.record_id = 8;
        same_time.provider = "Microsoft-Windows-DistributedCOM".to_string();
        same_time.event_id = 10016;

        let mut events = vec![older, undated, same_time, newer];
        sort_events(&mut events);
        let order: Vec<u64> = events.iter().map(|event| event.record_id).collect();
        assert_eq!(order, vec![8, 3, 9, 0]);
        assert_eq!(events[3].time_secs, None);

        let counts = priority_counts(&events);
        assert_eq!(counts, [1, 1, 1, 1]);
        assert_eq!(counts.iter().sum::<usize>(), events.len());
    }

    #[test]
    fn reliability_filter_skips_install_noise_but_keeps_problems() {
        assert!(!keep_reliability_record(
            "Microsoft-Windows-WindowsUpdateClient",
            19,
            "Installation Successful: Windows successfully installed the following update: Foo"
        ));
        assert!(!keep_reliability_record(
            "MsiInstaller",
            1033,
            "Windows Installer installed the product. Product Name: Foo"
        ));
        assert!(!keep_reliability_record("MsiInstaller", 1034, "Windows Installer removed the product."));
        assert!(!keep_reliability_record("EventLog", 6008, "   "));
        assert!(keep_reliability_record(
            "Microsoft-Windows-WindowsUpdateClient",
            20,
            "Installation Failure: Windows failed to install the following update with error 0x80073D02: Foo"
        ));
        assert!(keep_reliability_record("Application Error", 1000, "Faulting application name: foo.exe"));
        assert!(keep_reliability_record("EventLog", 6008, "The previous system shutdown was unexpected."));
        // Unknown sources are kept so a new failure type is not hidden.
        assert!(keep_reliability_record("Contoso-Service", 123, "Something stopped working."));
        // Known harmless records that slip past the text filter are still skipped.
        assert!(!keep_reliability_record(
            "Microsoft-Windows-WindowsUpdateClient",
            19,
            "Windows installed an update."
        ));
    }

    #[test]
    fn reliability_records_use_the_same_translator() {
        let record = ReliabilityRecord {
            time_secs: Some(1_797_780_645),
            time_utc: short_timestamp(1_797_780_645),
            source: "Application Error".to_string(),
            event_id: 1000,
            logfile: "Application".to_string(),
            message: "Faulting application name: demo.exe".to_string(),
        };
        let explanation = record.explanation();
        assert!(explanation.known);
        assert_eq!(explanation.priority, EventPriority::WorthChecking);
        assert_eq!(record.time_utc, "2026-12-20 15:30 UTC");
    }

    #[test]
    fn stability_points_keep_expected_shape() {
        let point = StabilityPoint {
            time_secs: 1_797_780_645,
            index: 7.5,
        };
        assert_eq!(point.index, 7.5);
        assert!(MAX_EVENTS >= 100);
        assert!(MAX_RELIABILITY_RECORDS >= 50);
        assert!(MAX_STABILITY_POINTS >= 100);
    }

    #[test]
    fn keeps_real_problems_ahead_of_busy_routine_noise() {
        let mut candidates = Vec::new();
        for index in 0..3u32 {
            let mut event = sample_event();
            event.level = 2;
            event.event_id = 1000;
            event.provider = "Application Error".to_string();
            event.record_id = 100 + u64::from(index);
            event.time_secs = Some(1_000 + u64::from(index));
            candidates.push(event);
        }
        for index in 0..200u32 {
            let mut event = sample_event();
            event.level = 2;
            event.event_id = 10029;
            event.provider = "Microsoft-Windows-DistributedCOM".to_string();
            event.record_id = 500 + u64::from(index);
            event.time_secs = Some(2_000 + u64::from(index));
            candidates.push(event);
        }
        let mut unknown = sample_event();
        unknown.level = 3;
        unknown.event_id = 9999;
        unknown.provider = "Contoso-Tool".to_string();
        unknown.record_id = 900;
        unknown.time_secs = Some(1_500);
        candidates.push(unknown);

        let selected = select_events(candidates);
        assert_eq!(selected.len(), MAX_EVENTS);
        // Real problems survive even when every routine error is newer.
        assert_eq!(
            selected
                .iter()
                .filter(|event| event.provider == "Application Error")
                .count(),
            3
        );
        assert_eq!(
            selected
                .iter()
                .filter(|event| event.provider == "Contoso-Tool")
                .count(),
            1
        );
        // Usually harmless noise only fills the leftover slots.
        assert_eq!(
            selected
                .iter()
                .filter(|event| event.provider == "Microsoft-Windows-DistributedCOM")
                .count(),
            MAX_EVENTS - 4
        );
        assert!(selected
            .windows(2)
            .all(|pair| pair[0].time_secs >= pair[1].time_secs));
    }

    #[cfg(not(windows))]
    #[test]
    fn non_windows_report_explains_itself() {
        let report = load_report();
        assert!(report.events.is_empty());
        assert!(report.events_error.unwrap().contains("Windows"));
        assert!(report.reliability_error.is_some());
        assert!(report.stability_error.is_some());
    }
}
