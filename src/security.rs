//! Read-only checks of selected Windows security settings.
//!
//! The page inspects Microsoft Defender, Windows Firewall, Remote Desktop,
//! SMBv1, User Account Control, Secure Boot, Windows Update, and BitLocker.
//! Every check only reads local state. It never changes a setting and never
//! uses the network. The only action that changes system activity is the
//! explicit **Run quick scan** button, which asks Microsoft Defender to scan
//! when the user clicks it. Pure parsing and evaluation stay host-tested;
//! registry and PowerShell collection are Windows-only.

use serde_json::Value;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DefenderStatus {
    pub antivirus_enabled: Option<bool>,
    pub realtime_enabled: Option<bool>,
    pub tamper_protected: Option<bool>,
    /// Age of the antivirus definitions in days, as reported by Windows.
    pub antivirus_signature_age: Option<u32>,
    /// Unix time (UTC) when the definitions were last updated.
    pub antivirus_signature_last_updated: Option<u64>,
    pub antivirus_signature_version: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BitLockerStatus {
    pub protection_status: Option<u32>,
    pub volume_status: Option<u32>,
    pub encryption_percentage: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BitLockerReading {
    NeedsAdmin,
    Unavailable,
    Status(BitLockerStatus),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Smb1Setting {
    Value(u32),
    Absent,
    Unreadable,
}

#[derive(Clone, Debug)]
pub struct SecuritySnapshot {
    pub defender: Option<DefenderStatus>,
    pub firewall_domain: Option<bool>,
    pub firewall_private: Option<bool>,
    pub firewall_public: Option<bool>,
    pub remote_desktop_deny: Option<u32>,
    pub smb1_server: Smb1Setting,
    pub smb1_driver_start: Smb1Setting,
    pub uac_enable_lua: Option<u32>,
    pub secure_boot_enabled: Option<u32>,
    pub wuauserv_start: Option<u32>,
    pub no_auto_update: Option<u32>,
    pub bitlocker: BitLockerReading,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecurityCategory {
    Antivirus,
    Network,
    System,
}

impl SecurityCategory {
    pub const ALL: [SecurityCategory; 3] = [
        SecurityCategory::Antivirus,
        SecurityCategory::Network,
        SecurityCategory::System,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SecurityCategory::Antivirus => "Antivirus protection",
            SecurityCategory::Network => "Network protection",
            SecurityCategory::System => "System protection",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckState {
    Good,
    Attention,
    Unknown,
}

impl CheckState {
    pub fn label(self) -> &'static str {
        match self {
            CheckState::Good => "Good",
            CheckState::Attention => "Needs attention",
            CheckState::Unknown => "Unknown",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecurityCheck {
    pub category: SecurityCategory,
    pub title: String,
    pub value: String,
    pub state: CheckState,
    pub detail: String,
}

fn first_object(json: &str) -> Option<Value> {
    let value: Value = serde_json::from_str(json.trim().trim_start_matches('\u{feff}')).ok()?;
    match value {
        Value::Array(items) => items.into_iter().next(),
        other => Some(other),
    }
}

fn json_number(value: &Value) -> Option<u32> {
    if let Some(number) = value.as_u64() {
        return Some(number.min(u32::MAX as u64) as u32);
    }
    value.as_str()?.trim().parse::<u32>().ok()
}

fn json_named_u32(value: &Value, names: &[(&str, u32)]) -> Option<u32> {
    if let Some(number) = json_number(value) {
        return Some(number);
    }
    let text = value.as_str()?.trim();
    names
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(text))
        .map(|(_, number)| *number)
}

fn parse_utc_value(value: &Value) -> Option<u64> {
    match value {
        Value::String(text) => crate::util::parse_iso_utc_secs(text),
        Value::Number(number) => {
            let raw = number.as_u64()?;
            if raw > 10_000_000_000 {
                Some(raw / 1_000)
            } else {
                Some(raw)
            }
        }
        _ => None,
    }
}

/// Parse the JSON printed by `Get-MpComputerStatus`.
pub fn parse_defender_status(json: &str) -> Option<DefenderStatus> {
    let value = first_object(json)?;
    let object = value.as_object()?;
    let flag = |name: &str| object.get(name).and_then(Value::as_bool);
    let signature_version = object
        .get("AntivirusSignatureVersion")
        .and_then(Value::as_str)
        .map(|text| text.trim().chars().take(64).collect::<String>())
        .filter(|text| !text.is_empty());
    let status = DefenderStatus {
        antivirus_enabled: flag("AntivirusEnabled"),
        realtime_enabled: flag("RealTimeProtectionEnabled"),
        tamper_protected: flag("IsTamperProtected"),
        antivirus_signature_age: object
            .get("AntivirusSignatureAge")
            .and_then(json_number),
        antivirus_signature_last_updated: object
            .get("AntivirusSignatureLastUpdated")
            .and_then(parse_utc_value),
        antivirus_signature_version: signature_version,
    };
    if status.antivirus_enabled.is_none()
        && status.realtime_enabled.is_none()
        && status.tamper_protected.is_none()
        && status.antivirus_signature_age.is_none()
        && status.antivirus_signature_last_updated.is_none()
        && status.antivirus_signature_version.is_none()
    {
        None
    } else {
        Some(status)
    }
}

fn bitlocker_protection_status(value: &Value) -> Option<u32> {
    json_named_u32(value, &[("Off", 0), ("On", 1), ("Unknown", 2)])
}

fn bitlocker_volume_status(value: &Value) -> Option<u32> {
    json_named_u32(
        value,
        &[
            ("FullyDecrypted", 0),
            ("FullyEncrypted", 1),
            ("EncryptionInProgress", 2),
            ("DecryptionInProgress", 3),
            ("EncryptionPaused", 4),
            ("DecryptionPaused", 5),
        ],
    )
}

/// Parse the JSON printed by `Get-BitLockerVolume` for the system drive.
pub fn parse_bitlocker_status(json: &str) -> Option<BitLockerStatus> {
    let value = first_object(json)?;
    let object = value.as_object()?;
    let status = BitLockerStatus {
        protection_status: object
            .get("ProtectionStatus")
            .and_then(bitlocker_protection_status),
        volume_status: object.get("VolumeStatus").and_then(bitlocker_volume_status),
        encryption_percentage: object.get("EncryptionPercentage").and_then(json_number),
    };
    if status.protection_status.is_none() && status.volume_status.is_none() {
        None
    } else {
        Some(status)
    }
}

fn make_check(
    category: SecurityCategory,
    title: &str,
    value: &str,
    state: CheckState,
    detail: impl Into<String>,
) -> SecurityCheck {
    SecurityCheck {
        category,
        title: title.to_string(),
        value: value.to_string(),
        state,
        detail: detail.into(),
    }
}

fn smb1_label(setting: Smb1Setting) -> String {
    match setting {
        Smb1Setting::Value(value) => value.to_string(),
        Smb1Setting::Absent => "not set".to_string(),
        Smb1Setting::Unreadable => "unreadable".to_string(),
    }
}

fn defender_check(
    title: &str,
    value: Option<bool>,
    on_detail: &str,
    off_detail: &str,
    unknown_detail: &str,
) -> SecurityCheck {
    let category = SecurityCategory::Antivirus;
    match value {
        Some(true) => make_check(category, title, "Enabled", CheckState::Good, on_detail),
        Some(false) => make_check(category, title, "Disabled", CheckState::Attention, off_detail),
        None => make_check(category, title, "Not available", CheckState::Unknown, unknown_detail),
    }
}

fn firewall_check(profile: &str, label: &str, enabled: Option<bool>) -> SecurityCheck {
    let title = format!("Firewall — {profile} network");
    match enabled {
        Some(true) => make_check(
            SecurityCategory::Network,
            &title,
            "Enabled",
            CheckState::Good,
            format!("Windows Firewall is on for the {label} network profile."),
        ),
        Some(false) => make_check(
            SecurityCategory::Network,
            &title,
            "Off",
            CheckState::Attention,
            format!("Windows Firewall is off for the {label} network profile."),
        ),
        None => make_check(
            SecurityCategory::Network,
            &title,
            "Not available",
            CheckState::Unknown,
            format!("The firewall setting for the {label} network profile could not be read."),
        ),
    }
}

fn volume_label(status: Option<u32>) -> &'static str {
    match status {
        Some(0) => "fully decrypted",
        Some(1) => "fully encrypted",
        Some(2) => "encryption in progress",
        Some(3) => "decryption in progress",
        Some(4) => "encryption paused",
        Some(5) => "decryption paused",
        _ => "volume status not reported",
    }
}

fn bitlocker_check(reading: BitLockerReading) -> SecurityCheck {
    let title = "Drive encryption (BitLocker)";
    let category = SecurityCategory::System;
    match reading {
        BitLockerReading::NeedsAdmin => make_check(
            category,
            title,
            "Administrator required",
            CheckState::Unknown,
            "Windows needs Administrator rights to read drive encryption status. Run Ferrite as administrator to check it.",
        ),
        BitLockerReading::Unavailable => make_check(
            category,
            title,
            "Not available",
            CheckState::Unknown,
            "Windows did not report drive encryption status. BitLocker may not be available on this edition.",
        ),
        BitLockerReading::Status(status) => {
            let volume = volume_label(status.volume_status);
            let percent = match (status.volume_status, status.encryption_percentage) {
                (Some(0) | Some(1), _) => String::new(),
                (_, Some(percent)) => format!(", {percent}% encrypted"),
                _ => String::new(),
            };
            match status.protection_status {
                Some(1) => make_check(
                    category,
                    title,
                    "On",
                    CheckState::Good,
                    format!(
                        "BitLocker protection is on for the system drive; the volume is {volume}{percent}."
                    ),
                ),
                Some(0) => make_check(
                    category,
                    title,
                    "Off",
                    CheckState::Attention,
                    format!(
                        "BitLocker protection is off for the system drive; the volume is {volume}{percent}."
                    ),
                ),
                Some(2) => make_check(
                    category,
                    title,
                    "Unknown",
                    CheckState::Unknown,
                    format!(
                        "Windows reported that BitLocker protection status is unknown; the volume is {volume}{percent}."
                    ),
                ),
                Some(other) => make_check(
                    category,
                    title,
                    "Unknown",
                    CheckState::Unknown,
                    format!(
                        "Windows returned an unrecognized BitLocker protection status ({other}); the volume is {volume}{percent}."
                    ),
                ),
                None => make_check(
                    category,
                    title,
                    "Unknown",
                    CheckState::Unknown,
                    format!(
                        "Windows did not report a BitLocker protection status; the volume is {volume}{percent}."
                    ),
                ),
            }
        }
    }
}

fn defender_definitions_check(defender: Option<&DefenderStatus>) -> SecurityCheck {
    let category = SecurityCategory::Antivirus;
    let title = "Defender definitions";
    let Some(status) = defender else {
        return make_check(
            category,
            title,
            "Not available",
            CheckState::Unknown,
            "Could not read Microsoft Defender definition age. Another antivirus app may manage this PC.",
        );
    };
    let details = |age: Option<u32>| {
        let mut parts = Vec::new();
        if let Some(age) = age {
            parts.push(format!(
                "Definition age: {age} {}.",
                if age == 1 { "day" } else { "days" }
            ));
        }
        if let Some(updated) = status.antivirus_signature_last_updated {
            parts.push(format!(
                "Last updated {}.",
                crate::util::display_timestamp_for_secs(updated)
            ));
        }
        if let Some(version) = &status.antivirus_signature_version {
            parts.push(format!("Version {version}."));
        }
        parts.join(" ")
    };
    match status.antivirus_signature_age {
        Some(age) if age <= 3 => make_check(
            category,
            title,
            "Up to date",
            CheckState::Good,
            format!("{} Defender definitions are current.", details(Some(age))),
        ),
        Some(age) if age <= 7 => make_check(
            category,
            title,
            "Update recommended",
            CheckState::Attention,
            format!(
                "{} Definitions are a few days old. Update them in Windows Security or Windows Update.",
                details(Some(age))
            ),
        ),
        Some(age) => make_check(
            category,
            title,
            "Out of date",
            CheckState::Attention,
            format!(
                "{} Definitions are more than a week old. Update them in Windows Security or Windows Update.",
                details(Some(age))
            ),
        ),
        None => {
            let detail = details(None);
            make_check(
                category,
                title,
                "Age not reported",
                CheckState::Unknown,
                if detail.is_empty() {
                    "Windows did not report Microsoft Defender definition age or version.".to_string()
                } else {
                    format!("Windows did not report the definition age. {detail}")
                },
            )
        }
    }
}

/// Turn a raw snapshot into the ordered list of checks shown on the page.
pub fn evaluate(snapshot: &SecuritySnapshot) -> Vec<SecurityCheck> {
    let mut checks = Vec::with_capacity(13);

    let defender = snapshot.defender.as_ref();
    checks.push(defender_check(
        "Microsoft Defender antivirus",
        defender.and_then(|status| status.antivirus_enabled),
        "Microsoft Defender antivirus is on.",
        "Microsoft Defender antivirus is off. Another antivirus app may be installed. Check Windows Security.",
        "Could not read whether Microsoft Defender antivirus is on. Another antivirus app may manage this PC.",
    ));
    checks.push(defender_check(
        "Real-time protection",
        defender.and_then(|status| status.realtime_enabled),
        "Real-time protection is on. New and changed files are scanned as they are used.",
        "Real-time protection is off. New and changed files may not be scanned as they are used.",
        "Could not read real-time protection status. Another antivirus app may manage this PC, or the Defender service is off.",
    ));
    checks.push(defender_check(
        "Tamper protection",
        defender.and_then(|status| status.tamper_protected),
        "Tamper protection is on. Defender settings are protected from changes.",
        "Tamper protection is off. Malware or other apps could change Defender settings.",
        "Could not read tamper protection status. Another antivirus app may manage this PC, or the Defender service is off.",
    ));
    checks.push(defender_definitions_check(defender));

    checks.push(firewall_check(
        "Domain",
        "domain",
        snapshot.firewall_domain,
    ));
    checks.push(firewall_check(
        "Private",
        "private",
        snapshot.firewall_private,
    ));
    checks.push(firewall_check(
        "Public",
        "public",
        snapshot.firewall_public,
    ));

    checks.push(match snapshot.remote_desktop_deny {
        Some(1) => make_check(
            SecurityCategory::Network,
            "Remote Desktop",
            "Off",
            CheckState::Good,
            "The PC does not accept Remote Desktop connections.",
        ),
        Some(0) => make_check(
            SecurityCategory::Network,
            "Remote Desktop",
            "On",
            CheckState::Attention,
            "Windows can accept Remote Desktop connections. Turn Remote Desktop off if you do not use it.",
        ),
        Some(other) => make_check(
            SecurityCategory::Network,
            "Remote Desktop",
            "Unexpected value",
            CheckState::Unknown,
            format!("Windows returned an unexpected Remote Desktop setting value ({other})."),
        ),
        None => make_check(
            SecurityCategory::Network,
            "Remote Desktop",
            "Not available",
            CheckState::Unknown,
            "The Remote Desktop setting could not be read from the registry.",
        ),
    });

    let smb1_server_on = snapshot.smb1_server == Smb1Setting::Value(1);
    let smb1_driver_active =
        matches!(snapshot.smb1_driver_start, Smb1Setting::Value(start) if start <= 3);
    checks.push(if smb1_server_on || smb1_driver_active {
        let source = if smb1_server_on {
            "The SMBv1 server setting is on."
        } else {
            "The SMBv1 driver is set to start on demand or automatically."
        };
        make_check(
            SecurityCategory::Network,
            "SMBv1",
            "Available",
            CheckState::Attention,
            format!("{source} Turn SMBv1 off unless an old device needs it."),
        )
    } else {
        match (snapshot.smb1_server, snapshot.smb1_driver_start) {
            (Smb1Setting::Unreadable, _) | (_, Smb1Setting::Unreadable) => make_check(
                SecurityCategory::Network,
                "SMBv1",
                "Not available",
                CheckState::Unknown,
                "The SMBv1 settings could not be fully read from the registry.",
            ),
            (Smb1Setting::Value(0), Smb1Setting::Value(4)) => make_check(
                SecurityCategory::Network,
                "SMBv1",
                "Disabled",
                CheckState::Good,
                "SMBv1 server support is off and the SMBv1 driver is disabled.",
            ),
            (Smb1Setting::Value(0), Smb1Setting::Absent) => make_check(
                SecurityCategory::Network,
                "SMBv1",
                "Disabled",
                CheckState::Good,
                "SMBv1 server support is off and no SMBv1 driver start value is present.",
            ),
            (Smb1Setting::Absent, Smb1Setting::Value(4)) => make_check(
                SecurityCategory::Network,
                "SMBv1",
                "Disabled",
                CheckState::Good,
                "The SMBv1 driver is disabled.",
            ),
            (Smb1Setting::Absent, Smb1Setting::Absent) => make_check(
                SecurityCategory::Network,
                "SMBv1",
                "Unknown",
                CheckState::Unknown,
                "Windows did not report an SMBv1 server value or an SMBv1 driver start value. SMBv1 is normally off on Windows 11, but Windows did not confirm the state.",
            ),
            (server, driver) => make_check(
                SecurityCategory::Network,
                "SMBv1",
                "Unexpected value",
                CheckState::Unknown,
                format!(
                    "Windows returned an unexpected SMBv1 setting (server {}, driver {}).",
                    smb1_label(server),
                    smb1_label(driver)
                ),
            ),
        }
    });

    checks.push(match snapshot.uac_enable_lua {
        Some(1) => make_check(
            SecurityCategory::System,
            "User Account Control (UAC)",
            "Enabled",
            CheckState::Good,
            "UAC is on. Admin changes ask for approval before they start.",
        ),
        Some(0) => make_check(
            SecurityCategory::System,
            "User Account Control (UAC)",
            "Disabled",
            CheckState::Attention,
            "UAC is off. Admin users run apps with full rights and no approval prompt.",
        ),
        Some(other) => make_check(
            SecurityCategory::System,
            "User Account Control (UAC)",
            "Unexpected value",
            CheckState::Unknown,
            format!("Windows returned an unexpected UAC setting value ({other})."),
        ),
        None => make_check(
            SecurityCategory::System,
            "User Account Control (UAC)",
            "Not available",
            CheckState::Unknown,
            "The UAC setting could not be read from the registry.",
        ),
    });

    checks.push(match snapshot.secure_boot_enabled {
        Some(1) => make_check(
            SecurityCategory::System,
            "Secure Boot",
            "Enabled",
            CheckState::Good,
            "Secure Boot is on. Windows checks boot software signatures at startup.",
        ),
        Some(0) => make_check(
            SecurityCategory::System,
            "Secure Boot",
            "Off",
            CheckState::Attention,
            "Secure Boot is off. The PC can start unsigned boot software.",
        ),
        Some(other) => make_check(
            SecurityCategory::System,
            "Secure Boot",
            "Unexpected value",
            CheckState::Unknown,
            format!("Windows returned an unexpected Secure Boot value ({other})."),
        ),
        None => make_check(
            SecurityCategory::System,
            "Secure Boot",
            "Not available",
            CheckState::Unknown,
            "Windows did not report a Secure Boot state. The PC may use legacy BIOS boot.",
        ),
    });

    checks.push(if snapshot.no_auto_update == Some(1) {
        make_check(
            SecurityCategory::System,
            "Windows Update",
            "Disabled by policy",
            CheckState::Attention,
            "A Windows Update policy turns off automatic updates.",
        )
    } else {
        match snapshot.wuauserv_start {
            Some(2) => make_check(
                SecurityCategory::System,
                "Windows Update",
                "Automatic",
                CheckState::Good,
                "The Windows Update service starts automatically.",
            ),
            Some(3) => make_check(
                SecurityCategory::System,
                "Windows Update",
                "Manual",
                CheckState::Good,
                "The Windows Update service starts on demand, and no policy value turns off automatic updates. This is normal on Windows 11.",
            ),
            Some(4) => make_check(
                SecurityCategory::System,
                "Windows Update",
                "Disabled",
                CheckState::Attention,
                "The Windows Update service is disabled. Windows may not install updates automatically.",
            ),
            Some(other) => make_check(
                SecurityCategory::System,
                "Windows Update",
                "Unexpected value",
                CheckState::Unknown,
                format!("Windows returned an unexpected Windows Update service start value ({other})."),
            ),
            None => make_check(
                SecurityCategory::System,
                "Windows Update",
                "Not available",
                CheckState::Unknown,
                "The Windows Update service setting could not be read.",
            ),
        }
    });

    checks.push(bitlocker_check(snapshot.bitlocker));
    checks
}

/// Count good, attention, and unknown checks.
pub fn counts(checks: &[SecurityCheck]) -> (usize, usize, usize) {
    let mut good = 0;
    let mut attention = 0;
    let mut unknown = 0;
    for check in checks {
        match check.state {
            CheckState::Good => good += 1,
            CheckState::Attention => attention += 1,
            CheckState::Unknown => unknown += 1,
        }
    }
    (good, attention, unknown)
}

fn summary_line(checks: &[SecurityCheck]) -> String {
    let (good, attention, unknown) = counts(checks);
    format!(
        "{} checks: {} good, {} need attention, {} unknown",
        checks.len(),
        good,
        attention,
        unknown
    )
}

/// Copyable plain-text report of the current checks.
pub fn report_text(checks: &[SecurityCheck]) -> String {
    let mut text = String::from("Ferrite security checks\n");
    text.push_str(&summary_line(checks));
    text.push_str("\n\n");
    for category in SecurityCategory::ALL {
        let rows: Vec<&SecurityCheck> = checks
            .iter()
            .filter(|check| check.category == category)
            .collect();
        if rows.is_empty() {
            continue;
        }
        text.push_str(category.label());
        text.push_str(":\n");
        for check in rows {
            text.push_str(&format!(
                "  {}: {} ({}) — {}\n",
                check.title,
                check.value,
                check.state.label(),
                check.detail
            ));
        }
        text.push('\n');
    }
    text.push_str(
        "Read-only checks of selected local Windows settings. Ferrite does not change these settings. A quick scan runs only when you click Run quick scan. This is not a full security audit.\n",
    );
    text
}

#[cfg(windows)]
const DEFENDER_SCRIPT: &str = "$ErrorActionPreference = 'Stop'; try { Get-MpComputerStatus | Select-Object AntivirusEnabled, RealTimeProtectionEnabled, IsTamperProtected, AntivirusSignatureAge, AntivirusSignatureLastUpdated, AntivirusSignatureVersion | ConvertTo-Json -Compress } catch { exit 1 }";

/// Outcome of an explicit Microsoft Defender quick scan started by the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QuickScanOutcome {
    Completed,
    /// The user stopped waiting. PowerShell was closed; Defender may finish
    /// the scan in the background.
    Cancelled,
    TimedOut,
    Failed(String),
}

/// Turn a raw Defender quick scan failure into a useful hint while keeping
/// the original message.
pub fn describe_quick_scan_failure(detail: &str) -> String {
    let detail = crate::util::clean_inline(detail);
    let detail = crate::util::truncate_chars(&detail, 300);
    let lower = detail.to_lowercase();
    let hint = if lower.contains("access is denied")
        || lower.contains("access denied")
        || lower.contains("0x80070005")
        || lower.contains("permission")
        || lower.contains("privilege")
        || lower.contains("administrator")
    {
        "Run Ferrite as administrator, then try the quick scan again."
    } else if lower.contains("not recognized")
        || lower.contains("not found")
        || lower.contains("0x800704c6")
        || lower.contains("service")
        || lower.contains("antimalware")
    {
        "Microsoft Defender may be turned off, replaced by another antivirus app, or its service is not running."
    } else {
        "You can also start a quick scan from Windows Security."
    };
    if detail.is_empty() {
        format!("Microsoft Defender did not finish the quick scan. {hint}")
    } else {
        format!("Microsoft Defender did not finish the quick scan: {detail} {hint}")
    }
}

#[cfg(windows)]
const QUICK_SCAN_SCRIPT: &str = "$ErrorActionPreference = 'Stop'; try { Start-MpScan -ScanType QuickScan; exit 0 } catch { [Console]::Error.WriteLine($_.Exception.Message); exit 1 }";

#[cfg(windows)]
pub const QUICK_SCAN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30 * 60);

/// Ask Microsoft Defender to run a quick scan. This needs Administrator rights
/// and returns only when `Start-MpScan` finishes. If `cancel` is set, the
/// PowerShell process is ended and `Cancelled` is returned; Defender may still
/// finish the scan in the background.
#[cfg(windows)]
pub fn run_quick_scan(cancel: &std::sync::atomic::AtomicBool) -> QuickScanOutcome {
    use std::io::Read;
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let program = crate::winutil::system32_dir()
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe");
    if !program.is_file() {
        return QuickScanOutcome::Failed("Windows PowerShell was not found.".to_string());
    }
    let mut child = match Command::new(program)
        .args(["-NoProfile", "-NonInteractive", "-Command", QUICK_SCAN_SCRIPT])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
    {
        Ok(child) => child,
        Err(error) => {
            return QuickScanOutcome::Failed(format!("Could not start Windows PowerShell: {error}"))
        }
    };
    let Some(mut stderr) = child.stderr.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return QuickScanOutcome::Failed("Could not read the quick scan output.".to_string());
    };
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stderr.read_to_end(&mut bytes);
        bytes
    });
    let deadline = Instant::now() + QUICK_SCAN_TIMEOUT;
    let outcome = loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            break QuickScanOutcome::Cancelled;
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                let bytes = reader.join().unwrap_or_default();
                let message = String::from_utf8_lossy(&bytes)
                    .trim_start_matches('\u{feff}')
                    .trim()
                    .to_string();
                break if status.success() {
                    QuickScanOutcome::Completed
                } else {
                    QuickScanOutcome::Failed(describe_quick_scan_failure(&message))
                };
            }
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                break QuickScanOutcome::TimedOut;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                break QuickScanOutcome::Failed(describe_quick_scan_failure(&error.to_string()));
            }
        }
    };
    outcome
}

#[cfg(windows)]
const BITLOCKER_SCRIPT: &str = "$ErrorActionPreference = 'Stop'; try { Get-BitLockerVolume -MountPoint $env:SystemDrive | Select-Object ProtectionStatus, VolumeStatus, EncryptionPercentage | ConvertTo-Json -Compress } catch { exit 1 }";

#[cfg(windows)]
fn read_dword(path: &str, name: &str) -> Option<u32> {
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY};
    use winreg::RegKey;

    let key = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(path, KEY_READ | KEY_WOW64_64KEY)
        .ok()?;
    key.get_value::<u32, _>(name).ok()
}

#[cfg(windows)]
fn read_firewall_profile(profile: &str) -> Option<bool> {
    let policy_path = format!(r"SOFTWARE\Policies\Microsoft\WindowsFirewall\{profile}");
    let local_path = format!(
        r"SYSTEM\CurrentControlSet\Services\SharedAccess\Parameters\FirewallPolicy\{profile}"
    );
    let value = read_dword(&policy_path, "EnableFirewall")
        .or_else(|| read_dword(&local_path, "EnableFirewall"))?;
    Some(value != 0)
}

#[cfg(windows)]
fn read_smb1_setting(path: &str, name: &str) -> Smb1Setting {
    use std::io::ErrorKind;
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY};
    use winreg::RegKey;

    let key = match RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(path, KEY_READ | KEY_WOW64_64KEY)
    {
        Ok(key) => key,
        Err(error) if error.kind() == ErrorKind::NotFound => return Smb1Setting::Absent,
        Err(_) => return Smb1Setting::Unreadable,
    };
    match key.get_value::<u32, _>(name) {
        Ok(value) => Smb1Setting::Value(value),
        Err(error) if error.kind() == ErrorKind::NotFound => Smb1Setting::Absent,
        Err(_) => Smb1Setting::Unreadable,
    }
}

#[cfg(windows)]
fn run_powershell(script: &str, timeout: std::time::Duration) -> Option<String> {
    use std::io::Read;
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let program = crate::winutil::system32_dir()
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe");
    if !program.is_file() {
        return None;
    }
    let mut child = Command::new(program)
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .ok()?;
    let Some(mut stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return None;
    };
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stdout.read_to_end(&mut bytes);
        bytes
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(25)),
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let bytes = reader.join().ok()?;
    if !status?.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&bytes)
        .trim_start_matches('\u{feff}')
        .trim()
        .to_string();
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

/// Read the local security settings and return the ordered checks.
///
/// This starts a short-lived hidden PowerShell process for Defender status and,
/// when elevated, for BitLocker status. It only reads settings. Run it on a
/// background thread.
#[cfg(windows)]
pub fn scan() -> Vec<SecurityCheck> {
    const POWERSHELL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
    let elevated = crate::winutil::is_elevated();
    let defender = run_powershell(DEFENDER_SCRIPT, POWERSHELL_TIMEOUT)
        .and_then(|json| parse_defender_status(&json));
    let bitlocker = if elevated {
        match run_powershell(BITLOCKER_SCRIPT, POWERSHELL_TIMEOUT)
            .and_then(|json| parse_bitlocker_status(&json))
        {
            Some(status) => BitLockerReading::Status(status),
            None => BitLockerReading::Unavailable,
        }
    } else {
        BitLockerReading::NeedsAdmin
    };
    let snapshot = SecuritySnapshot {
        defender,
        firewall_domain: read_firewall_profile("DomainProfile"),
        firewall_private: read_firewall_profile("StandardProfile"),
        firewall_public: read_firewall_profile("PublicProfile"),
        remote_desktop_deny: read_dword(
            r"SYSTEM\CurrentControlSet\Control\Terminal Server",
            "fDenyTSConnections",
        ),
        smb1_server: read_smb1_setting(
            r"SYSTEM\CurrentControlSet\Services\LanmanServer\Parameters",
            "SMB1",
        ),
        smb1_driver_start: read_smb1_setting(r"SYSTEM\CurrentControlSet\Services\mrxsmb10", "Start"),
        uac_enable_lua: read_dword(
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System",
            "EnableLUA",
        ),
        secure_boot_enabled: read_dword(
            r"SYSTEM\CurrentControlSet\Control\SecureBoot\State",
            "UEFISecureBootEnabled",
        ),
        wuauserv_start: read_dword(r"SYSTEM\CurrentControlSet\Services\wuauserv", "Start"),
        no_auto_update: read_dword(
            r"SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate\AU",
            "NoAutoUpdate",
        ),
        bitlocker,
    };
    evaluate(&snapshot)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn healthy_snapshot() -> SecuritySnapshot {
        SecuritySnapshot {
            defender: Some(DefenderStatus {
                antivirus_enabled: Some(true),
                realtime_enabled: Some(true),
                tamper_protected: Some(true),
                antivirus_signature_age: Some(0),
                antivirus_signature_last_updated: Some(1_797_780_645),
                antivirus_signature_version: Some("1.437.123.0".to_string()),
            }),
            firewall_domain: Some(true),
            firewall_private: Some(true),
            firewall_public: Some(true),
            remote_desktop_deny: Some(1),
            smb1_server: Smb1Setting::Value(0),
            smb1_driver_start: Smb1Setting::Value(4),
            uac_enable_lua: Some(1),
            secure_boot_enabled: Some(1),
            wuauserv_start: Some(3),
            no_auto_update: None,
            bitlocker: BitLockerReading::Status(BitLockerStatus {
                protection_status: Some(1),
                volume_status: Some(1),
                encryption_percentage: Some(100),
            }),
        }
    }

    #[test]
    fn parses_defender_json_objects_and_arrays() {
        let json = r#"{"AntivirusEnabled":true,"RealTimeProtectionEnabled":true,"IsTamperProtected":true}"#;
        let status = parse_defender_status(json).expect("status");
        assert_eq!(status.antivirus_enabled, Some(true));
        assert_eq!(status.realtime_enabled, Some(true));
        assert_eq!(status.tamper_protected, Some(true));

        let signatures = r#"{"AntivirusSignatureAge":2,"AntivirusSignatureLastUpdated":"/Date(1797780645000)/","AntivirusSignatureVersion":" 1.437.123.0 "}"#;
        let status = parse_defender_status(signatures).expect("signature status");
        assert_eq!(status.antivirus_signature_age, Some(2));
        assert_eq!(status.antivirus_signature_last_updated, Some(1_797_780_645));
        assert_eq!(status.antivirus_signature_version.as_deref(), Some("1.437.123.0"));
        assert_eq!(status.antivirus_enabled, None);
        let iso = r#"{"AntivirusSignatureLastUpdated":"2026-12-20T15:30:45.0000000Z"}"#;
        assert_eq!(
            parse_defender_status(iso).and_then(|status| status.antivirus_signature_last_updated),
            Some(1_797_780_645)
        );

        let array = r#"[{"AntivirusEnabled":false,"RealTimeProtectionEnabled":false}]"#;
        let status = parse_defender_status(array).expect("status");
        assert_eq!(status.antivirus_enabled, Some(false));
        assert_eq!(status.realtime_enabled, Some(false));
        assert_eq!(status.tamper_protected, None);
        assert!(parse_defender_status("null").is_none());
        assert!(parse_defender_status("{}").is_none());
        assert!(parse_defender_status("not json").is_none());
        assert!(parse_defender_status("\u{feff}{\"AntivirusEnabled\":true}").is_some());
    }

    #[test]
    fn parses_bitlocker_json_numbers_and_names() {
        let json = r#"{"ProtectionStatus":1,"VolumeStatus":1,"EncryptionPercentage":100}"#;
        let status = parse_bitlocker_status(json).expect("status");
        assert_eq!(status.protection_status, Some(1));
        assert_eq!(status.volume_status, Some(1));
        assert_eq!(status.encryption_percentage, Some(100));

        let named = r#"[{"ProtectionStatus":"On","VolumeStatus":"FullyEncrypted"}]"#;
        let status = parse_bitlocker_status(named).expect("status");
        assert_eq!(status.protection_status, Some(1));
        assert_eq!(status.volume_status, Some(1));
        let unknown = r#"{"ProtectionStatus":"Unknown","VolumeStatus":"Unknown"}"#;
        let status = parse_bitlocker_status(unknown).expect("status");
        assert_eq!(status.protection_status, Some(2));
        assert_eq!(status.volume_status, None);
        assert!(parse_bitlocker_status("[]").is_none());
        assert!(parse_bitlocker_status("{}").is_none());
    }

    #[test]
    fn healthy_snapshot_marks_all_checks_good() {
        let checks = evaluate(&healthy_snapshot());
        assert_eq!(checks.len(), 13);
        let (good, attention, unknown) = counts(&checks);
        assert_eq!((good, attention, unknown), (13, 0, 0));
        let definitions = checks
            .iter()
            .find(|check| check.title == "Defender definitions")
            .expect("definitions check");
        assert_eq!(definitions.value, "Up to date");
        assert!(definitions.detail.contains("0 days"));
        assert!(definitions.detail.contains("2026-12-20 15:30:45 UTC"));
        assert!(definitions.detail.contains("1.437.123.0"));
        assert!(checks
            .iter()
            .all(|check| check.state == CheckState::Good && !check.detail.is_empty()));
        let categories: Vec<SecurityCategory> = checks.iter().map(|check| check.category).collect();
        assert_eq!(categories.first(), Some(&SecurityCategory::Antivirus));
        assert_eq!(categories.last(), Some(&SecurityCategory::System));
    }

    #[test]
    fn disabled_protections_need_attention() {
        let mut snapshot = healthy_snapshot();
        snapshot.defender = Some(DefenderStatus {
            antivirus_enabled: Some(false),
            realtime_enabled: Some(false),
            tamper_protected: Some(false),
            antivirus_signature_age: Some(0),
            antivirus_signature_last_updated: Some(1_797_780_645),
            antivirus_signature_version: Some("1.437.123.0".to_string()),
        });
        snapshot.firewall_public = Some(false);
        snapshot.remote_desktop_deny = Some(0);
        snapshot.smb1_driver_start = Smb1Setting::Value(3);
        snapshot.uac_enable_lua = Some(0);
        snapshot.secure_boot_enabled = Some(0);
        snapshot.no_auto_update = Some(1);
        snapshot.bitlocker = BitLockerReading::Status(BitLockerStatus {
            protection_status: Some(0),
            volume_status: Some(0),
            encryption_percentage: Some(0),
        });
        let checks = evaluate(&snapshot);
        let (good, attention, unknown) = counts(&checks);
        assert_eq!((good, attention, unknown), (3, 10, 0));
        let find = |title: &str| checks
            .iter()
            .find(|check| check.title == title)
            .expect("check");
        assert_eq!(find("Microsoft Defender antivirus").value, "Disabled");
        assert_eq!(find("Real-time protection").state, CheckState::Attention);
        assert_eq!(find("Tamper protection").state, CheckState::Attention);
        assert_eq!(find("Firewall — Public network").value, "Off");
        assert_eq!(find("Firewall — Domain network").state, CheckState::Good);
        assert_eq!(find("Remote Desktop").value, "On");
        assert_eq!(find("SMBv1").value, "Available");
        assert_eq!(find("User Account Control (UAC)").value, "Disabled");
        assert_eq!(find("Secure Boot").value, "Off");
        assert_eq!(find("Windows Update").value, "Disabled by policy");
        assert_eq!(find("Drive encryption (BitLocker)").value, "Off");
    }

    #[test]
    fn missing_data_is_reported_as_unknown_not_healthy() {
        let snapshot = SecuritySnapshot {
            defender: None,
            firewall_domain: None,
            firewall_private: None,
            firewall_public: None,
            remote_desktop_deny: None,
            smb1_server: Smb1Setting::Unreadable,
            smb1_driver_start: Smb1Setting::Unreadable,
            uac_enable_lua: None,
            secure_boot_enabled: None,
            wuauserv_start: None,
            no_auto_update: None,
            bitlocker: BitLockerReading::NeedsAdmin,
        };
        let checks = evaluate(&snapshot);
        let (good, attention, unknown) = counts(&checks);
        assert_eq!((good, attention, unknown), (0, 0, 13));
        let smb = checks
            .iter()
            .find(|check| check.title == "SMBv1")
            .expect("check");
        assert_eq!(smb.value, "Not available");
        assert_eq!(smb.state, CheckState::Unknown);
        let bitlocker = checks
            .iter()
            .find(|check| check.title == "Drive encryption (BitLocker)")
            .expect("check");
        assert_eq!(bitlocker.value, "Administrator required");
        assert_eq!(bitlocker.state, CheckState::Unknown);
        assert!(bitlocker.detail.contains("Administrator rights"));
        assert!(checks
            .iter()
            .filter(|check| check.category == SecurityCategory::Antivirus)
            .all(|check| check.state == CheckState::Unknown));
    }

    #[test]
    fn update_and_smb1_edge_values_are_honest() {
        let mut snapshot = healthy_snapshot();
        snapshot.wuauserv_start = Some(4);
        snapshot.smb1_server = Smb1Setting::Value(0);
        snapshot.smb1_driver_start = Smb1Setting::Value(4);
        let checks = evaluate(&snapshot);
        let update = checks
            .iter()
            .find(|check| check.title == "Windows Update")
            .expect("check");
        assert_eq!(update.value, "Disabled");
        assert_eq!(update.state, CheckState::Attention);
        let smb = checks
            .iter()
            .find(|check| check.title == "SMBv1")
            .expect("check");
        assert_eq!(smb.value, "Disabled");
        assert_eq!(smb.state, CheckState::Good);

        snapshot.smb1_server = Smb1Setting::Value(0);
        snapshot.smb1_driver_start = Smb1Setting::Value(3);
        let checks = evaluate(&snapshot);
        let smb = checks
            .iter()
            .find(|check| check.title == "SMBv1")
            .expect("check");
        assert_eq!(smb.value, "Available");
        assert_eq!(smb.state, CheckState::Attention);

        snapshot.smb1_server = Smb1Setting::Absent;
        snapshot.smb1_driver_start = Smb1Setting::Absent;
        let checks = evaluate(&snapshot);
        let smb = checks
            .iter()
            .find(|check| check.title == "SMBv1")
            .expect("check");
        assert_eq!(smb.value, "Unknown");
        assert_eq!(smb.state, CheckState::Unknown);

        snapshot.smb1_server = Smb1Setting::Value(0);
        snapshot.smb1_driver_start = Smb1Setting::Absent;
        let checks = evaluate(&snapshot);
        let smb = checks
            .iter()
            .find(|check| check.title == "SMBv1")
            .expect("check");
        assert_eq!(smb.value, "Disabled");
        assert_eq!(smb.state, CheckState::Good);

        snapshot.wuauserv_start = Some(2);
        let checks = evaluate(&snapshot);
        assert_eq!(
            checks
                .iter()
                .find(|check| check.title == "Windows Update")
                .map(|check| check.value.as_str()),
            Some("Automatic")
        );
    }

    #[test]
    fn bitlocker_unknown_status_is_reported_as_unknown() {
        let mut snapshot = healthy_snapshot();
        snapshot.bitlocker = BitLockerReading::Status(BitLockerStatus {
            protection_status: Some(2),
            volume_status: Some(1),
            encryption_percentage: Some(100),
        });
        let checks = evaluate(&snapshot);
        let bitlocker = checks
            .iter()
            .find(|check| check.title == "Drive encryption (BitLocker)")
            .expect("check");
        assert_eq!(bitlocker.value, "Unknown");
        assert_eq!(bitlocker.state, CheckState::Unknown);
        assert!(bitlocker.detail.contains("protection status is unknown"));
        assert!(!bitlocker.detail.contains("unrecognized"));
    }

    #[test]
    fn defender_definitions_age_sets_state() {
        let mut snapshot = healthy_snapshot();
        let set_age = |snapshot: &mut SecuritySnapshot, age: Option<u32>| {
            snapshot.defender.as_mut().expect("defender").antivirus_signature_age = age;
        };
        set_age(&mut snapshot, Some(5));
        let check = evaluate(&snapshot)
            .into_iter()
            .find(|check| check.title == "Defender definitions")
            .expect("check");
        assert_eq!(check.value, "Update recommended");
        assert_eq!(check.state, CheckState::Attention);
        set_age(&mut snapshot, Some(10));
        let check = evaluate(&snapshot)
            .into_iter()
            .find(|check| check.title == "Defender definitions")
            .expect("check");
        assert_eq!(check.value, "Out of date");
        assert_eq!(check.state, CheckState::Attention);
        set_age(&mut snapshot, None);
        snapshot.defender.as_mut().expect("defender").antivirus_signature_last_updated = None;
        snapshot.defender.as_mut().expect("defender").antivirus_signature_version = None;
        let check = evaluate(&snapshot)
            .into_iter()
            .find(|check| check.title == "Defender definitions")
            .expect("check");
        assert_eq!(check.value, "Age not reported");
        assert_eq!(check.state, CheckState::Unknown);
        snapshot.defender = None;
        let check = evaluate(&snapshot)
            .into_iter()
            .find(|check| check.title == "Defender definitions")
            .expect("check");
        assert_eq!(check.state, CheckState::Unknown);
    }

    #[test]
    fn quick_scan_failures_get_actionable_hints() {
        let denied = describe_quick_scan_failure("Access is denied. (0x80070005)");
        assert!(denied.contains("Access is denied"));
        assert!(denied.contains("Run Ferrite as administrator"));
        let missing = describe_quick_scan_failure("Start-MpScan : The term 'Start-MpScan' is not recognized");
        assert!(missing.contains("another antivirus app"));
        let other = describe_quick_scan_failure("");
        assert!(other.contains("did not finish"));
        assert!(other.contains("Windows Security"));
    }

    #[test]
    fn report_lists_every_check_and_categories() {
        let checks = evaluate(&healthy_snapshot());
        let report = report_text(&checks);
        assert!(report.starts_with("Ferrite security checks\n13 checks: 13 good, 0 need attention, 0 unknown"));
        for category in SecurityCategory::ALL {
            assert!(report.contains(category.label()));
        }
        for check in &checks {
            assert!(report.contains(&check.title));
        }
        assert!(report.contains("Read-only checks"));
        assert!(report.contains("not a full security audit"));
    }
}
