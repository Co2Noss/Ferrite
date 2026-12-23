//! Read-only checks of selected Windows security settings, plus explicit
//! user-triggered Defender folder exclusion helpers.
//!
//! The page inspects Microsoft Defender, Windows Firewall, Remote Desktop,
//! SMBv1, User Account Control, Secure Boot, Windows Update, and BitLocker.
//! Every check only reads local state, never changes a setting, and never
//! uses the network. The actions that change system activity are explicit
//! buttons only: **Run quick scan**, which asks Microsoft Defender to scan,
//! and the **Game Folder Defender Exclusion** helper, which adds or removes a
//! folder the user picks after confirmation. Those exclusion helpers are a
//! deliberate, narrow exception to the normal rule that this module does not
//! start `powershell.exe`: the user asked for `Add-MpPreference` and
//! `Remove-MpPreference` directly. They run Windows PowerShell without a
//! console window on a helper thread, pass the selected path through an
//! environment variable so it cannot inject commands, require Administrator
//! rights, and never add wildcard or whole-drive exclusions. Pure parsing,
//! validation, and evaluation stay host-tested; registry reads and Windows
//! management (WMI) queries are Windows-only.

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

/// Parse a CIM/DMTF datetime such as `20261220153045.000000+000` as Unix
/// seconds (UTC). WMI returns Defender's last signature update in this form.
pub fn parse_cim_datetime_utc_secs(text: &str) -> Option<u64> {
    let text = text.trim();
    let bytes = text.as_bytes();
    if bytes.len() < 14 || !bytes[..14].iter().all(u8::is_ascii_digit) {
        return None;
    }
    let number = |range: std::ops::Range<usize>| text.get(range)?.parse::<i64>().ok();
    let year = number(0..4)?;
    let month = number(4..6)?;
    let day = number(6..8)?;
    let hour = number(8..10)?;
    let minute = number(10..12)?;
    let second = number(12..14)?;
    if !(1..=12).contains(&month)
        || !(1..=days_in_month(year, month)).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }
    let mut offset = &text[14..];
    if let Some(rest) = offset.strip_prefix('.') {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        offset = &rest[digits..];
    }
    let offset_minutes = if offset.is_empty() || offset == "Z" || offset == "z" {
        0
    } else {
        let sign = match offset.as_bytes()[0] {
            b'+' => 1,
            b'-' => -1,
            _ => return None,
        };
        let digits = &offset[1..];
        if !digits.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let value: i64 = digits.parse().ok()?;
        match digits.len() {
            3 => sign * value,
            4 => sign * ((value / 100) * 60 + value % 100),
            _ => return None,
        }
    };
    let days = days_from_civil(year, month, day);
    let seconds = days * 86_400 + hour * 3_600 + minute * 60 + second - offset_minutes * 60;
    u64::try_from(seconds).ok()
}

/// Convert an OLE Automation date (days since 1899-12-30, as carried by
/// `VT_DATE`) to Unix seconds. Negative or non-finite values are rejected.
pub fn ole_date_to_unix_secs(date: f64) -> Option<u64> {
    if !date.is_finite() || date < 0.0 {
        return None;
    }
    let seconds = ((date - 25_569.0) * 86_400.0).round();
    if seconds < 0.0 || seconds > u64::MAX as f64 {
        None
    } else {
        Some(seconds as u64)
    }
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month_prime = (month + 9) % 12;
    let day_of_year = (153 * month_prime + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        2 => 28,
        _ => 0,
    }
}

/// Normalize raw Defender readings from Windows. Trims and caps the signature
/// version and returns `None` when Windows reported no Defender values at all.
pub fn defender_status_from_readings(readings: DefenderStatus) -> Option<DefenderStatus> {
    let signature_version = readings
        .antivirus_signature_version
        .map(|text| text.trim().chars().take(64).collect::<String>())
        .filter(|text| !text.is_empty());
    let status = DefenderStatus {
        antivirus_signature_version: signature_version,
        ..readings
    };
    if status == DefenderStatus::default() {
        None
    } else {
        Some(status)
    }
}

/// Build a `BitLockerStatus` from the raw `Win32_EncryptableVolume` values.
/// Returns `None` when neither protection nor conversion status was reported.
pub fn bitlocker_status_from_readings(
    protection_status: Option<u32>,
    volume_status: Option<u32>,
    encryption_percentage: Option<u32>,
) -> Option<BitLockerStatus> {
    if protection_status.is_none() && volume_status.is_none() {
        return None;
    }
    Some(BitLockerStatus {
        protection_status,
        volume_status,
        encryption_percentage,
    })
}

/// Split a Defender platform folder name such as `4.18.26110.10-0` into
/// numeric parts so newer versions sort after older ones.
pub fn version_sort_key(name: &str) -> Vec<u32> {
    name.split(|character: char| !character.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .filter_map(|part| part.parse::<u32>().ok())
        .collect()
}

/// Run `work` on a helper thread and wait at most `timeout` for its result.
/// A timed-out helper thread is left to finish on its own and its result is
/// dropped.
#[cfg_attr(not(windows), allow(dead_code))]
fn run_with_timeout<T: Send + 'static>(
    timeout: std::time::Duration,
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = sender.send(work());
    });
    receiver.recv_timeout(timeout).ok()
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

/// Outcome of an explicit Microsoft Defender quick scan started by the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QuickScanOutcome {
    Completed,
    /// The user stopped waiting. The scan process was closed; Defender may
    /// finish the scan in the background.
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
    let unfinished = "Microsoft Defender did not finish the quick scan";
    let (lead, hint) = if lower.contains("access is denied")
        || lower.contains("access denied")
        || lower.contains("0x80070005")
        || lower.contains("permission")
        || lower.contains("privilege")
        || lower.contains("administrator")
    {
        (
            unfinished,
            "Run Ferrite as administrator, then try the quick scan again.",
        )
    } else if lower.contains("not recognized")
        || lower.contains("not found")
        || lower.contains("0x800704c6")
        || lower.contains("service")
        || lower.contains("antimalware")
    {
        (
            unfinished,
            "Microsoft Defender may be turned off, replaced by another antivirus app, or its service is not running.",
        )
    } else if lower.contains("threat")
        || lower.contains("code 2")
        || lower.contains("remediation")
        || lower.contains("unremediated")
    {
        (
            "Microsoft Defender finished the quick scan with a result that needs your attention",
            "Open Windows Security to review the scan result and finish any step it asks for.",
        )
    } else {
        (
            unfinished,
            "You can also start a quick scan from Windows Security.",
        )
    };
    if detail.is_empty() {
        format!("{lead}. {hint}")
    } else {
        format!("{lead}: {detail} {hint}")
    }
}

/// Map a finished `MpCmdRun.exe` exit code and captured output to an outcome.
/// Exit code 0 means no malware was found or found malware was remediated;
/// exit code 2 means malware needs action or the scan failed.
pub fn quick_scan_outcome_from_exit(
    code: Option<i32>,
    stderr: &[u8],
    stdout: &[u8],
) -> QuickScanOutcome {
    if code == Some(0) {
        return QuickScanOutcome::Completed;
    }
    let clean = |bytes: &[u8]| {
        String::from_utf8_lossy(bytes)
            .trim_start_matches('\u{feff}')
            .trim()
            .to_string()
    };
    let stderr = clean(stderr);
    let stdout = clean(stdout);
    let detail = if !stderr.is_empty() {
        stderr
    } else if !stdout.is_empty() {
        stdout
    } else if code == Some(2) {
        "MpCmdRun.exe returned code 2: a threat needs action or the scan failed.".to_string()
    } else {
        code.map(|code| format!("MpCmdRun.exe exited with code {code}."))
            .unwrap_or_default()
    };
    QuickScanOutcome::Failed(describe_quick_scan_failure(&detail))
}

/// Time budget for each Defender and BitLocker status query.
#[cfg(windows)]
const STATUS_QUERY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

#[cfg(windows)]
pub const QUICK_SCAN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30 * 60);

/// Pick the newest Defender platform `MpCmdRun.exe` under `platform`, or fall
/// back to `legacy` (the `Windows Defender` folder under Program Files).
#[cfg_attr(not(windows), allow(dead_code))]
fn find_mpcmdrun_in(
    platform: Option<&std::path::Path>,
    legacy: Option<&std::path::Path>,
) -> Option<std::path::PathBuf> {
    use std::path::PathBuf;

    if let Some(platform) = platform {
        if let Ok(entries) = std::fs::read_dir(platform) {
            let mut folders: Vec<PathBuf> = entries
                .filter_map(|entry| entry.ok().map(|entry| entry.path()))
                .filter(|path| path.is_dir())
                .collect();
            folders.sort_by_key(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .map(version_sort_key)
                    .unwrap_or_default()
            });
            for folder in folders.iter().rev() {
                let candidate = folder.join("MpCmdRun.exe");
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    let candidate = legacy?.join("MpCmdRun.exe");
    candidate.is_file().then_some(candidate)
}

/// Find the newest Microsoft Defender platform `MpCmdRun.exe`, falling back to
/// the legacy `%ProgramFiles%\Windows Defender` location. Uses Windows known
/// folders so environment variables cannot redirect the elevated scan tool.
#[cfg(windows)]
fn find_mpcmdrun() -> Option<std::path::PathBuf> {
    use windows::Win32::UI::Shell::{FOLDERID_ProgramData, FOLDERID_ProgramFiles};

    let platform = crate::winutil::known_folder(&FOLDERID_ProgramData).map(|base| {
        base.join("Microsoft")
            .join("Windows Defender")
            .join("Platform")
    });
    let legacy = crate::winutil::known_folder(&FOLDERID_ProgramFiles)
        .map(|base| base.join("Windows Defender"));
    find_mpcmdrun_in(platform.as_deref(), legacy.as_deref())
}

#[cfg(windows)]
fn read_pipe(pipe: impl std::io::Read + Send + 'static) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut pipe = pipe;
        let mut bytes = Vec::new();
        let _ = pipe.read_to_end(&mut bytes);
        bytes
    })
}

/// Ask Microsoft Defender to run a quick scan. This needs Administrator rights
/// and returns only when `MpCmdRun.exe -Scan -ScanType 1` finishes. If `cancel`
/// is set, the scan process is ended and `Cancelled` is returned; Defender may
/// still finish the scan in the background.
#[cfg(windows)]
pub fn run_quick_scan(cancel: &std::sync::atomic::AtomicBool) -> QuickScanOutcome {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let Some(program) = find_mpcmdrun() else {
        return QuickScanOutcome::Failed(describe_quick_scan_failure(
            "MpCmdRun.exe was not found.",
        ));
    };
    let mut child = match Command::new(&program)
        .args(["-Scan", "-ScanType", "1"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
    {
        Ok(child) => child,
        Err(error) => {
            return QuickScanOutcome::Failed(format!(
                "Could not start Microsoft Defender's scan tool: {error}"
            ))
        }
    };
    let stdout_reader = child.stdout.take().map(read_pipe);
    let stderr_reader = child.stderr.take().map(read_pipe);
    let deadline = Instant::now() + QUICK_SCAN_TIMEOUT;
    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return QuickScanOutcome::Cancelled;
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                let stderr = stderr_reader
                    .map(|reader| reader.join().unwrap_or_default())
                    .unwrap_or_default();
                let stdout = stdout_reader
                    .map(|reader| reader.join().unwrap_or_default())
                    .unwrap_or_default();
                return quick_scan_outcome_from_exit(status.code(), &stderr, &stdout);
            }
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return QuickScanOutcome::TimedOut;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return QuickScanOutcome::Failed(describe_quick_scan_failure(&error.to_string()));
            }
        }
    }
}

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
struct ComGuard;

#[cfg(windows)]
impl Drop for ComGuard {
    fn drop(&mut self) {
        // SAFETY: `init_com` only returns a guard after successful COM
        // initialization on this thread.
        unsafe { windows::Win32::System::Com::CoUninitialize() };
    }
}

#[cfg(windows)]
fn init_com() -> Option<ComGuard> {
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
    // SAFETY: no pointers are passed; COM is initialized for the current
    // helper thread only and released by the guard on drop.
    let result = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    if result.is_ok() {
        Some(ComGuard)
    } else {
        None
    }
}

#[cfg(windows)]
use windows::core::{BSTR, PCWSTR, VARIANT};
#[cfg(windows)]
use windows::Win32::System::Wmi::{IWbemClassObject, IWbemServices};

#[cfg(windows)]
fn connect_wmi(namespace: &str) -> Option<IWbemServices> {
    use windows::Win32::System::Com::{
        CoCreateInstance, CoSetProxyBlanket, CLSCTX_INPROC_SERVER, EOAC_NONE,
        RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE,
    };
    use windows::Win32::System::Wmi::{IWbemContext, IWbemLocator, WbemLocator};

    // SAFETY: WMI's locator is created in-process with no outer object; the
    // returned interface is released by the caller.
    let locator: IWbemLocator = unsafe {
        CoCreateInstance(
            &WbemLocator,
            None::<&windows::core::IUnknown>,
            CLSCTX_INPROC_SERVER,
        )
    }
    .ok()?;
    // SAFETY: all strings are valid for the call and no credentials or context
    // are used; the returned connection is released by the caller.
    let services: IWbemServices = unsafe {
        locator
            .ConnectServer(
                &BSTR::from(namespace),
                None::<&BSTR>,
                None::<&BSTR>,
                None::<&BSTR>,
                0,
                None::<&BSTR>,
                None::<&IWbemContext>,
            )
            .ok()?
    };
    // The Defender namespace denies COM callers with the default identify
    // impersonation level. Set WinNT authentication with impersonation on the
    // returned proxy; unlike process-wide COM security, this also works when
    // another thread already initialized COM security for the UI.
    const RPC_C_AUTHN_WINNT: u32 = 10;
    const RPC_C_AUTHZ_NONE: u32 = 0;
    // SAFETY: `services` is a live proxy and all arguments are valid values.
    unsafe {
        CoSetProxyBlanket(
            &services,
            RPC_C_AUTHN_WINNT,
            RPC_C_AUTHZ_NONE,
            PCWSTR::null(),
            RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE,
            None,
            EOAC_NONE,
        )
    }
    .ok()?;
    Some(services)
}

#[cfg(windows)]
fn query_first_object(
    services: &IWbemServices,
    query: &str,
    deadline: std::time::Instant,
) -> Option<IWbemClassObject> {
    use windows::Win32::System::Wmi::{
        IWbemContext, WBEM_FLAG_FORWARD_ONLY, WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_GENERIC_FLAG_TYPE,
    };

    let flags = WBEM_GENERIC_FLAG_TYPE(WBEM_FLAG_FORWARD_ONLY.0 | WBEM_FLAG_RETURN_IMMEDIATELY.0);
    // SAFETY: the WQL language and query are valid strings and the returned
    // enumerator is released at the end of this function.
    let enumerator = unsafe {
        services
            .ExecQuery(
                &BSTR::from("WQL"),
                &BSTR::from(query),
                flags,
                None::<&IWbemContext>,
            )
            .ok()?
    };
    let remaining = deadline.saturating_duration_since(std::time::Instant::now());
    if remaining.is_zero() {
        return None;
    }
    let wait_ms = remaining.as_millis().min(i32::MAX as u128) as i32;
    let mut objects = [None];
    let mut returned = 0u32;
    // SAFETY: `objects` has one slot and WMI writes at most one object into it;
    // the call waits only up to the remaining status timeout, so a hung
    // provider cannot keep this helper thread blocked after the timeout.
    let result = unsafe { enumerator.Next(wait_ms, &mut objects, &mut returned) };
    if result.is_err() || returned == 0 {
        return None;
    }
    objects[0].take()
}

#[cfg(windows)]
fn variant_tag(value: &VARIANT) -> u16 {
    // SAFETY: reading the type tag of an initialized VARIANT is always valid.
    unsafe { value.as_raw().Anonymous.Anonymous.vt }
}

#[cfg(windows)]
fn wmi_property(object: &IWbemClassObject, name: PCWSTR) -> Option<VARIANT> {
    let mut value = VARIANT::new();
    // SAFETY: `object` is a live WMI object, `name` is a static NUL-terminated
    // string, and `value` is a valid VARIANT that WMI fills or leaves empty.
    // Its Drop implementation clears any value WMI stored.
    unsafe {
        object.Get(name, 0, &mut value, None, None).ok()?;
    }
    // WMI reports missing properties as VT_EMPTY or VT_NULL. Treat both as
    // missing so they become Unknown instead of a coerced false or zero.
    const VT_EMPTY_TAG: u16 = 0;
    const VT_NULL_TAG: u16 = 1;
    let tag = variant_tag(&value);
    if tag == VT_EMPTY_TAG || tag == VT_NULL_TAG {
        None
    } else {
        Some(value)
    }
}

#[cfg(windows)]
fn wmi_bool(object: &IWbemClassObject, name: PCWSTR) -> Option<bool> {
    const VT_BOOL_TAG: u16 = 11;
    let value = wmi_property(object, name)?;
    if variant_tag(&value) != VT_BOOL_TAG {
        return None;
    }
    bool::try_from(&value).ok()
}

#[cfg(windows)]
fn wmi_u32(object: &IWbemClassObject, name: PCWSTR) -> Option<u32> {
    // VARENUM tags for signed and unsigned integer types.
    let value = wmi_property(object, name)?;
    match variant_tag(&value) {
        2 | 3 | 16 | 17 | 18 | 19 | 22 | 23 => u32::try_from(&value).ok(),
        _ => None,
    }
}

#[cfg(windows)]
fn wmi_string(object: &IWbemClassObject, name: PCWSTR) -> Option<String> {
    const VT_BSTR_TAG: u16 = 8;
    let value = wmi_property(object, name)?;
    if variant_tag(&value) != VT_BSTR_TAG {
        return None;
    }
    BSTR::try_from(&value)
        .ok()
        .map(|text| text.to_string())
        .filter(|text| !text.is_empty())
}

#[cfg(windows)]
fn variant_timestamp_secs(value: &VARIANT) -> Option<u64> {
    // VARENUM tags: VT_DATE = 7, VT_BSTR = 8.
    const VT_DATE_TAG: u16 = 7;
    const VT_BSTR_TAG: u16 = 8;
    match variant_tag(value) {
        VT_BSTR_TAG => {
            let text = BSTR::try_from(value).ok()?.to_string();
            parse_cim_datetime_utc_secs(&text)
        }
        VT_DATE_TAG => {
            // SAFETY: for VT_DATE the union stores an OLE Automation date.
            let date = unsafe { value.as_raw().Anonymous.Anonymous.Anonymous.date };
            ole_date_to_unix_secs(date)
        }
        _ => None,
    }
}

#[cfg(windows)]
fn read_defender_status() -> Option<DefenderStatus> {
    use windows::core::w;

    let deadline = std::time::Instant::now() + STATUS_QUERY_TIMEOUT;
    let _com = init_com()?;
    let services = connect_wmi(r"ROOT\Microsoft\Windows\Defender")?;
    let object = query_first_object(
        &services,
        "SELECT AntivirusEnabled, RealTimeProtectionEnabled, IsTamperProtected, AntivirusSignatureAge, AntivirusSignatureLastUpdated, AntivirusSignatureVersion FROM MSFT_MpComputerStatus",
        deadline,
    )?;
    let last_updated = wmi_property(&object, w!("AntivirusSignatureLastUpdated"))
        .and_then(|value| variant_timestamp_secs(&value));
    defender_status_from_readings(DefenderStatus {
        antivirus_enabled: wmi_bool(&object, w!("AntivirusEnabled")),
        realtime_enabled: wmi_bool(&object, w!("RealTimeProtectionEnabled")),
        tamper_protected: wmi_bool(&object, w!("IsTamperProtected")),
        antivirus_signature_age: wmi_u32(&object, w!("AntivirusSignatureAge")),
        antivirus_signature_last_updated: last_updated,
        antivirus_signature_version: wmi_string(&object, w!("AntivirusSignatureVersion")),
    })
}

#[cfg(windows)]
fn system_drive_letter() -> Option<String> {
    use windows::Win32::UI::Shell::FOLDERID_Windows;

    let windows_dir = crate::winutil::known_folder(&FOLDERID_Windows)?;
    let letter = windows_dir.to_string_lossy().chars().next()?;
    if !letter.is_ascii_alphabetic() {
        return None;
    }
    Some(format!("{}:", letter.to_ascii_uppercase()))
}

#[cfg(windows)]
fn wmi_conversion_percentage(services: &IWbemServices, object: &IWbemClassObject) -> Option<u32> {
    use windows::core::w;
    use windows::Win32::System::Wmi::{IWbemContext, WBEM_GENERIC_FLAG_TYPE};

    let path = wmi_string(object, w!("__PATH"))?;
    let mut out_params: Option<IWbemClassObject> = None;
    // SAFETY: the object path names the queried volume instance, the method
    // takes no input parameters, and WMI writes the output parameters into the
    // initialized slot.
    unsafe {
        services
            .ExecMethod(
                &BSTR::from(path),
                &BSTR::from("GetConversionStatus"),
                WBEM_GENERIC_FLAG_TYPE(0),
                None::<&IWbemContext>,
                None::<&IWbemClassObject>,
                Some(&mut out_params),
                None,
            )
            .ok()?;
    }
    wmi_u32(&out_params?, w!("EncryptionPercentage"))
}

#[cfg(windows)]
fn read_bitlocker_status() -> Option<BitLockerStatus> {
    use windows::core::w;

    let deadline = std::time::Instant::now() + STATUS_QUERY_TIMEOUT;
    let _com = init_com()?;
    let services = connect_wmi(r"ROOT\CIMV2\Security\MicrosoftVolumeEncryption")?;
    let drive = system_drive_letter()?;
    // `__PATH` is needed for GetConversionStatus and is only returned when it
    // is named in the query.
    let query = format!(
        "SELECT __PATH, DriveLetter, ProtectionStatus, ConversionStatus FROM Win32_EncryptableVolume WHERE DriveLetter = '{drive}'"
    );
    let object = query_first_object(&services, &query, deadline)?;
    let protection_status = wmi_u32(&object, w!("ProtectionStatus"));
    let volume_status = wmi_u32(&object, w!("ConversionStatus"));
    let encryption_percentage = wmi_conversion_percentage(&services, &object);
    bitlocker_status_from_readings(protection_status, volume_status, encryption_percentage)
}

/// Read the local security settings and return the ordered checks.
///
/// Defender status comes from a read-only WMI query, and BitLocker status from
/// a second WMI query when Ferrite is already elevated. Each query runs on a
/// helper thread with a 10-second timeout. It only reads settings. Run it on a
/// background thread.
#[cfg(windows)]
pub fn scan() -> Vec<SecurityCheck> {
    let elevated = crate::winutil::is_elevated();
    let defender = run_with_timeout(STATUS_QUERY_TIMEOUT, read_defender_status).flatten();
    let bitlocker = if elevated {
        match run_with_timeout(STATUS_QUERY_TIMEOUT, read_bitlocker_status).flatten() {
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

// --- Game Folder Defender Exclusion helpers ---
//
// The read-only checks above never start PowerShell. The exclusion helpers
// below are the explicit user-triggered exception described in the module
// documentation. They only add or remove a single folder path chosen by the
// user and never touch Defender's protection toggles.

fn trim_exclusion_input(input: &str) -> &str {
    let mut text = input.trim();
    loop {
        let bytes = text.as_bytes();
        if bytes.len() >= 2
            && ((bytes[0] == b'"' && bytes[bytes.len() - 1] == b'"')
                || (bytes[0] == b'\'' && bytes[bytes.len() - 1] == b'\''))
        {
            text = text[1..text.len() - 1].trim();
        } else {
            break;
        }
    }
    text
}

fn has_windows_absolute_prefix(text: &str) -> bool {
    let bytes = text.as_bytes();
    let drive_absolute = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/');
    drive_absolute || text.starts_with("\\\\") || text.starts_with("//")
}

fn path_is_root(path: &std::path::Path) -> bool {
    if path.parent().is_none() {
        return true;
    }
    let text = path.to_string_lossy();
    let trimmed = text.trim_end_matches(|character| character == '\\' || character == '/');
    let bytes = trimmed.as_bytes();
    bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

/// Validate and normalize a user-selected folder for adding a Microsoft
/// Defender exclusion. Surrounding whitespace and matching quotes are removed.
/// Empty input, control characters, quotes, wildcards, relative paths,
/// missing paths, files, and drive/filesystem roots are rejected so the helper
/// cannot exclude a whole drive or an unintended pattern.
pub fn validate_exclusion_folder(input: &str) -> Result<String, String> {
    let text = trim_exclusion_input(input);
    if text.is_empty() {
        return Err("Choose a game folder to exclude.".to_string());
    }
    if text.chars().count() > 32_000 {
        return Err("The folder path is too long.".to_string());
    }
    if text.chars().any(char::is_control) {
        return Err("The folder path contains control characters.".to_string());
    }
    if text.contains('"') {
        return Err("The folder path contains a double quote.".to_string());
    }
    if text
        .chars()
        .any(|character| matches!(character, '*' | '?' | '<' | '>' | '|'))
    {
        return Err(
            "Choose one exact folder path. Wildcards and pattern characters are not allowed."
                .to_string(),
        );
    }
    let path = std::path::Path::new(text);
    if !path.is_absolute() && !has_windows_absolute_prefix(text) {
        return Err("Choose a full folder path, such as C:\\Games\\My Game.".to_string());
    }
    if path
        .components()
        .any(|part| matches!(part, std::path::Component::ParentDir | std::path::Component::CurDir))
    {
        return Err("The folder path cannot contain relative path segments.".to_string());
    }
    let trimmed = text.trim_end_matches(|character| character == '\\' || character == '/');
    if path_is_root(path) || path_is_root(std::path::Path::new(trimmed)) {
        return Err("Choose a game folder, not a whole drive or filesystem root.".to_string());
    }
    if !path.is_dir() {
        return Err(format!("That folder does not exist or cannot be read: {text}"));
    }
    let normalized = trimmed;
    if normalized.is_empty() {
        return Err("Choose a game folder, not a whole drive or filesystem root.".to_string());
    }
    Ok(normalized.to_string())
}

/// Validate an exclusion argument for removal. The folder may already be gone,
/// so the path does not need to exist; empty input, control characters, and
/// double quotes are still rejected.
pub fn validate_exclusion_argument(input: &str) -> Result<String, String> {
    let text = trim_exclusion_input(input);
    if text.is_empty() {
        return Err("The exclusion path is empty.".to_string());
    }
    if text.chars().count() > 32_000 {
        return Err("The exclusion path is too long.".to_string());
    }
    if text.chars().any(char::is_control) {
        return Err("The exclusion path contains control characters.".to_string());
    }
    if text.contains('"') {
        return Err("The exclusion path contains a double quote.".to_string());
    }
    Ok(text.to_string())
}

/// Format a value as a PowerShell single-quoted literal, doubling any single
/// quotes inside it. The Defender helpers pass paths through an environment
/// variable instead, but this helper keeps quoting behavior tested and clear.
pub fn powershell_single_quoted(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

/// Parse the JSON printed by `(Get-MpPreference).ExclusionPath | ConvertTo-Json
/// -Compress`. Accepts nothing/`null`, one JSON string, or an array of strings;
/// trims entries, drops blanks, and removes duplicates while keeping order.
pub fn parse_exclusion_list(json: &str) -> Vec<String> {
    let text = json.trim().trim_start_matches('\u{feff}');
    if text.is_empty() || text.eq_ignore_ascii_case("null") {
        return Vec::new();
    }
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
        return Vec::new();
    };
    let mut paths: Vec<String> = Vec::new();
    let mut push = |item: &str| {
        let cleaned = item.trim();
        if !cleaned.is_empty() && !paths.iter().any(|existing| existing == cleaned) {
            paths.push(cleaned.to_string());
        }
    };
    match value {
        serde_json::Value::String(item) => push(&item),
        serde_json::Value::Array(items) => {
            for item in items {
                if let serde_json::Value::String(item) = item {
                    push(&item);
                }
            }
        }
        _ => {}
    }
    paths
}

#[cfg(windows)]
const EXCLUSION_PATH_ENV: &str = "FERRITE_EXCLUSION_PATH";
#[cfg(windows)]
const PICKER_INITIAL_ENV: &str = "FERRITE_PICKER_INITIAL";
#[cfg(windows)]
const DEFENDER_QUERY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(45);
#[cfg(windows)]
const FOLDER_PICKER_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15 * 60);
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[cfg(windows)]
const LIST_EXCLUSIONS_SCRIPT: &str = "$ErrorActionPreference = 'Stop'; $items = @((Get-MpPreference -ErrorAction Stop).ExclusionPath | Where-Object { -not [string]::IsNullOrWhiteSpace([string]$_) }); if ($items.Count -eq 0) { '[]' } else { ConvertTo-Json -InputObject @($items) -Compress }";
#[cfg(windows)]
const ADD_EXCLUSION_SCRIPT: &str = "$ErrorActionPreference = 'Stop'; Add-MpPreference -ExclusionPath $env:FERRITE_EXCLUSION_PATH -ErrorAction Stop";
#[cfg(windows)]
const REMOVE_EXCLUSION_SCRIPT: &str = "$ErrorActionPreference = 'Stop'; Remove-MpPreference -ExclusionPath $env:FERRITE_EXCLUSION_PATH -ErrorAction Stop";
#[cfg(windows)]
const PICK_FOLDER_SCRIPT: &str = "$ErrorActionPreference = 'Stop'; Add-Type -AssemblyName System.Windows.Forms; $dialog = New-Object System.Windows.Forms.FolderBrowserDialog; $dialog.Description = 'Select a game folder to exclude from Microsoft Defender scanning'; $dialog.ShowNewFolderButton = $false; if ($env:FERRITE_PICKER_INITIAL) { if (Test-Path -LiteralPath $env:FERRITE_PICKER_INITIAL -PathType Container) { $dialog.SelectedPath = $env:FERRITE_PICKER_INITIAL } }; $result = $dialog.ShowDialog(); if ($result -eq [System.Windows.Forms.DialogResult]::OK) { [Console]::Out.Write($dialog.SelectedPath) }";

#[cfg(windows)]
struct PowerShellOutput {
    code: Option<i32>,
    stdout: String,
    stderr: String,
    timed_out: bool,
}

#[cfg(windows)]
fn powershell_program() -> std::path::PathBuf {
    let candidate = crate::winutil::system32_dir()
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe");
    if candidate.is_file() {
        candidate
    } else {
        std::path::PathBuf::from("powershell.exe")
    }
}

#[cfg(windows)]
fn decode_powershell(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .trim_start_matches('\u{feff}')
        .to_string()
}

/// Run Windows PowerShell with no profile and no console window, streaming
/// output through reader threads so pipes cannot deadlock. The optional
/// environment value keeps user-selected paths out of the script text.
#[cfg(windows)]
fn run_powershell(
    script: &str,
    sta: bool,
    env: Option<(&str, &str)>,
    timeout: std::time::Duration,
) -> Result<PowerShellOutput, String> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    let mut command = Command::new(powershell_program());
    command.arg("-NoProfile").arg("-NonInteractive");
    if sta {
        command.arg("-STA");
    }
    command
        .arg("-Command")
        .arg(script)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .env_remove(EXCLUSION_PATH_ENV)
        .env_remove(PICKER_INITIAL_ENV);
    if let Some((key, value)) = env {
        command.env(key, value);
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("Could not start Windows PowerShell: {error}"))?;
    let stdout_reader = child.stdout.take().map(read_pipe);
    let stderr_reader = child.stderr.take().map(read_pipe);
    let deadline = Instant::now() + timeout;
    let mut timed_out = false;
    let mut status = None;
    loop {
        match child.try_wait() {
            Ok(Some(finished)) => {
                status = Some(finished);
                break;
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    timed_out = true;
                    let _ = child.kill();
                    let _ = child.wait();
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                break;
            }
        }
    }
    let stdout = stdout_reader
        .map(|reader| reader.join().unwrap_or_default())
        .unwrap_or_default();
    let stderr = stderr_reader
        .map(|reader| reader.join().unwrap_or_default())
        .unwrap_or_default();
    Ok(PowerShellOutput {
        code: status.and_then(|status| status.code()),
        stdout: decode_powershell(&stdout),
        stderr: decode_powershell(&stderr),
        timed_out,
    })
}

#[cfg(windows)]
fn require_defender_admin() -> Result<(), String> {
    if crate::winutil::is_elevated() {
        Ok(())
    } else {
        Err(
            "Administrator rights are required to manage Microsoft Defender exclusions. Run Ferrite as administrator, then try again."
                .to_string(),
        )
    }
}

#[cfg(windows)]
fn powershell_failure_detail(output: &PowerShellOutput) -> String {
    let raw = if !output.stderr.trim().is_empty() {
        output.stderr.trim()
    } else {
        output.stdout.trim()
    };
    let cleaned = crate::util::clean_inline(raw);
    crate::util::truncate_chars(&cleaned, 300)
}

/// Read the current Microsoft Defender exclusion paths. Requires Administrator
/// rights. Runs on a callable background thread; the UI must call it from a
/// worker thread so the window never waits on PowerShell.
#[cfg(windows)]
pub fn list_defender_exclusions() -> Result<Vec<String>, String> {
    require_defender_admin()?;
    let output = run_powershell(LIST_EXCLUSIONS_SCRIPT, false, None, DEFENDER_QUERY_TIMEOUT)?;
    if output.timed_out {
        return Err("Microsoft Defender did not respond in time while reading exclusions.".to_string());
    }
    if output.code != Some(0) {
        let detail = powershell_failure_detail(&output);
        return Err(if detail.is_empty() {
            format!(
                "Could not read Microsoft Defender exclusions (PowerShell exit code {}).",
                output.code.map_or("unknown".to_string(), |code| code.to_string())
            )
        } else {
            format!("Could not read Microsoft Defender exclusions: {detail}")
        });
    }
    let raw = output.stdout.trim();
    if raw.is_empty() || raw.eq_ignore_ascii_case("null") {
        return Ok(Vec::new());
    }
    if serde_json::from_str::<serde_json::Value>(raw).is_err() {
        let detail = crate::util::truncate_chars(&crate::util::clean_inline(raw), 200);
        return Err(format!(
            "Windows returned an unexpected Defender exclusion list: {detail}"
        ));
    }
    Ok(parse_exclusion_list(raw))
}

/// Add one user-selected folder to Microsoft Defender's exclusion list. The
/// caller must confirm the exact folder with the user first. Requires
/// Administrator rights and runs PowerShell on the calling background thread.
#[cfg(windows)]
pub fn add_defender_exclusion(path: &str) -> Result<String, String> {
    require_defender_admin()?;
    let folder = validate_exclusion_folder(path)?;
    let output = run_powershell(
        ADD_EXCLUSION_SCRIPT,
        false,
        Some((EXCLUSION_PATH_ENV, &folder)),
        DEFENDER_QUERY_TIMEOUT,
    )?;
    if output.timed_out {
        return Err("Microsoft Defender did not respond in time while adding the exclusion.".to_string());
    }
    if output.code != Some(0) {
        let detail = powershell_failure_detail(&output);
        return Err(if detail.is_empty() {
            format!(
                "Microsoft Defender could not add the exclusion (PowerShell exit code {}).",
                output.code.map_or("unknown".to_string(), |code| code.to_string())
            )
        } else {
            format!("Microsoft Defender could not add the exclusion: {detail}")
        });
    }
    Ok(format!(
        "Added a Microsoft Defender exclusion for this user-selected folder: {folder}"
    ))
}

/// Remove one exclusion path from Microsoft Defender. The folder no longer
/// needs to exist. Requires Administrator rights and runs PowerShell on the
/// calling background thread.
#[cfg(windows)]
pub fn remove_defender_exclusion(path: &str) -> Result<String, String> {
    require_defender_admin()?;
    let target = validate_exclusion_argument(path)?;
    let output = run_powershell(
        REMOVE_EXCLUSION_SCRIPT,
        false,
        Some((EXCLUSION_PATH_ENV, &target)),
        DEFENDER_QUERY_TIMEOUT,
    )?;
    if output.timed_out {
        return Err("Microsoft Defender did not respond in time while removing the exclusion.".to_string());
    }
    if output.code != Some(0) {
        let detail = powershell_failure_detail(&output);
        return Err(if detail.is_empty() {
            format!(
                "Microsoft Defender could not remove the exclusion (PowerShell exit code {}).",
                output.code.map_or("unknown".to_string(), |code| code.to_string())
            )
        } else {
            format!("Microsoft Defender could not remove the exclusion: {detail}")
        });
    }
    Ok(format!("Removed the Microsoft Defender exclusion: {target}"))
}

/// Open the native Windows folder picker through Windows PowerShell in STA
/// mode. Runs hidden on the calling background thread and blocks until the
/// user chooses a folder or cancels (bounded to 15 minutes). Returns
/// `Ok(None)` on cancel. The initial folder travels through an environment
/// variable, never the script text.
#[cfg(windows)]
pub fn pick_folder_dialog(initial: Option<&str>) -> Result<Option<std::path::PathBuf>, String> {
    let initial = initial.map(str::trim).filter(|text| !text.is_empty());
    let env = initial.map(|text| (PICKER_INITIAL_ENV, text));
    let output = run_powershell(PICK_FOLDER_SCRIPT, true, env, FOLDER_PICKER_TIMEOUT)?;
    if output.timed_out {
        return Err("The folder picker closed after waiting too long.".to_string());
    }
    if output.code != Some(0) {
        let detail = powershell_failure_detail(&output);
        return Err(if detail.is_empty() {
            "The Windows folder picker could not open.".to_string()
        } else {
            format!("The Windows folder picker could not open: {detail}")
        });
    }
    let selected = output
        .stdout
        .trim_end_matches(|character| character == '\r' || character == '\n');
    if selected.is_empty() {
        Ok(None)
    } else {
        Ok(Some(std::path::PathBuf::from(selected)))
    }
}

#[cfg(not(windows))]
pub fn list_defender_exclusions() -> Result<Vec<String>, String> {
    Err("Microsoft Defender exclusions are only available on Windows.".to_string())
}

#[cfg(not(windows))]
pub fn add_defender_exclusion(_path: &str) -> Result<String, String> {
    Err("Microsoft Defender exclusions are only available on Windows.".to_string())
}

#[cfg(not(windows))]
pub fn remove_defender_exclusion(_path: &str) -> Result<String, String> {
    Err("Microsoft Defender exclusions are only available on Windows.".to_string())
}

#[cfg(not(windows))]
pub fn pick_folder_dialog(_initial: Option<&str>) -> Result<Option<std::path::PathBuf>, String> {
    Err("The Windows folder picker is only available on Windows.".to_string())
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
    fn defender_readings_trim_version_and_require_data() {
        let status = defender_status_from_readings(DefenderStatus {
            antivirus_enabled: Some(true),
            realtime_enabled: Some(true),
            tamper_protected: Some(true),
            ..DefenderStatus::default()
        })
        .expect("status");
        assert_eq!(status.antivirus_enabled, Some(true));
        assert_eq!(status.realtime_enabled, Some(true));
        assert_eq!(status.tamper_protected, Some(true));
        assert_eq!(status.antivirus_signature_age, None);

        let long_version = format!("  {}  ", "9".repeat(80));
        let status = defender_status_from_readings(DefenderStatus {
            antivirus_signature_age: Some(2),
            antivirus_signature_last_updated: Some(1_797_780_645),
            antivirus_signature_version: Some(long_version),
            ..DefenderStatus::default()
        })
        .expect("signature status");
        assert_eq!(status.antivirus_signature_age, Some(2));
        assert_eq!(status.antivirus_signature_last_updated, Some(1_797_780_645));
        assert_eq!(
            status.antivirus_signature_version.as_deref().map(str::len),
            Some(64)
        );
        assert_eq!(status.antivirus_enabled, None);

        let blank_version = defender_status_from_readings(DefenderStatus {
            antivirus_signature_version: Some("   ".to_string()),
            ..DefenderStatus::default()
        });
        assert!(blank_version.is_none());
        assert!(defender_status_from_readings(DefenderStatus::default()).is_none());
    }

    #[test]
    fn parses_cim_datetimes_and_ole_dates() {
        assert_eq!(
            parse_cim_datetime_utc_secs("20261220153045.000000+000"),
            Some(1_797_780_645)
        );
        assert_eq!(
            parse_cim_datetime_utc_secs(" 20261220103045.123456-300 "),
            Some(1_797_780_645)
        );
        assert_eq!(
            parse_cim_datetime_utc_secs("20261220153045+000"),
            Some(1_797_780_645)
        );
        assert_eq!(
            parse_cim_datetime_utc_secs("20261220153045.000000Z"),
            Some(1_797_780_645)
        );
        assert_eq!(
            parse_cim_datetime_utc_secs("19700101000000.000000+000"),
            Some(0)
        );
        assert!(parse_cim_datetime_utc_secs("").is_none());
        assert!(parse_cim_datetime_utc_secs("not a date").is_none());
        assert!(parse_cim_datetime_utc_secs("20261320153045.000000+000").is_none());
        assert!(parse_cim_datetime_utc_secs("20260231120000.000000+000").is_none());
        assert!(parse_cim_datetime_utc_secs("20260229120000.000000+000").is_none());
        assert!(parse_cim_datetime_utc_secs("20240229120000.000000+000").is_some());
        assert!(parse_cim_datetime_utc_secs("20261220153045.000000+00").is_none());
        assert!(parse_cim_datetime_utc_secs("19691231235959.000000+000").is_none());

        // 2026-12-20 15:30:45 UTC as an OLE Automation date (days since 1899-12-30).
        let ole = 25_569.0 + 20_807.0 + (15.0 * 3_600.0 + 30.0 * 60.0 + 45.0) / 86_400.0;
        assert_eq!(ole_date_to_unix_secs(ole), Some(1_797_780_645));
        assert_eq!(ole_date_to_unix_secs(25_569.0), Some(0));
        assert!(ole_date_to_unix_secs(-1.0).is_none());
        assert!(ole_date_to_unix_secs(f64::NAN).is_none());
    }

    #[test]
    fn bitlocker_readings_require_a_status() {
        let status = bitlocker_status_from_readings(Some(1), Some(1), Some(100)).expect("status");
        assert_eq!(status.protection_status, Some(1));
        assert_eq!(status.volume_status, Some(1));
        assert_eq!(status.encryption_percentage, Some(100));

        let partial = bitlocker_status_from_readings(None, Some(2), None).expect("volume status");
        assert_eq!(partial.protection_status, None);
        assert_eq!(partial.volume_status, Some(2));
        assert_eq!(partial.encryption_percentage, None);

        assert!(bitlocker_status_from_readings(None, None, Some(50)).is_none());
        assert!(bitlocker_status_from_readings(None, None, None).is_none());
    }

    #[test]
    fn find_mpcmdrun_prefers_newest_platform_folder_then_legacy() {
        let root = std::env::temp_dir().join(format!(
            "ferrite-security-test-mpcmdrun-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let platform = root.join("Platform");
        let legacy = root.join("Windows Defender");
        let older = platform.join("4.18.26100.4-0");
        let newer = platform.join("4.18.26110.10-0");
        let current = platform.join("CurrentVersion");
        for folder in [&older, &newer, &current] {
            std::fs::create_dir_all(folder).expect("create platform folder");
            std::fs::write(folder.join("MpCmdRun.exe"), b"fake")
                .expect("write platform tool");
        }
        std::fs::create_dir_all(&legacy).expect("create legacy folder");
        let legacy_tool = legacy.join("MpCmdRun.exe");
        std::fs::write(&legacy_tool, b"fake").expect("write legacy tool");

        let newest = find_mpcmdrun_in(Some(&platform), Some(&legacy));
        std::fs::remove_dir_all(&platform).expect("remove platform folder");
        let fallback = find_mpcmdrun_in(Some(&platform), Some(&legacy));
        std::fs::remove_file(&legacy_tool).expect("remove legacy tool");
        let missing = find_mpcmdrun_in(Some(&platform), Some(&legacy));
        let _ = std::fs::remove_dir_all(&root);

        let newest_expected = newer.join("MpCmdRun.exe");
        let fallback_expected = legacy.join("MpCmdRun.exe");
        assert_eq!(newest.as_deref(), Some(newest_expected.as_path()));
        assert_eq!(fallback.as_deref(), Some(fallback_expected.as_path()));
        assert_eq!(missing, None);
    }

    #[test]
    fn version_sort_key_orders_defender_platform_folders() {
        let mut folders = [
            "4.18.26100.4-0",
            "CurrentVersion",
            "4.18.26110.10-0",
            "4.18.9.1",
        ];
        folders.sort_by_key(|name| version_sort_key(name));
        assert_eq!(
            folders,
            [
                "CurrentVersion",
                "4.18.9.1",
                "4.18.26100.4-0",
                "4.18.26110.10-0"
            ]
        );
        assert!(version_sort_key("4.18.26110.10-0") > version_sort_key("4.18.26100.4-0"));
    }

    #[test]
    fn timeout_helper_returns_fast_results_and_limits_slow_ones() {
        let fast = run_with_timeout(std::time::Duration::from_secs(1), || Some(7));
        assert_eq!(fast.flatten(), Some(7));

        let started = std::time::Instant::now();
        let slow = run_with_timeout(std::time::Duration::from_millis(20), || {
            std::thread::sleep(std::time::Duration::from_millis(500));
            1
        });
        assert_eq!(slow, None);
        assert!(started.elapsed() < std::time::Duration::from_millis(450));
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
        let missing = describe_quick_scan_failure("The antimalware service could not be started (0x800704c6)");
        assert!(missing.contains("another antivirus app"));
        let tool_missing = describe_quick_scan_failure("MpCmdRun.exe was not found.");
        assert!(tool_missing.contains("MpCmdRun.exe was not found."));
        assert!(tool_missing.contains("another antivirus app"));
        let threat = describe_quick_scan_failure(
            "MpCmdRun.exe returned code 2: a threat needs action or the scan failed.",
        );
        assert!(threat.contains("needs your attention"));
        assert!(!threat.contains("did not finish"));
        assert!(threat.contains("Windows Security"));
        assert!(threat.contains("finish any step"));
        let other = describe_quick_scan_failure("");
        assert!(other.contains("did not finish"));
        assert!(other.contains("Windows Security"));
    }

    #[test]
    fn quick_scan_outcome_maps_exit_codes_and_output() {
        assert_eq!(
            quick_scan_outcome_from_exit(Some(0), b"warning text", b"scan output"),
            QuickScanOutcome::Completed
        );
        match quick_scan_outcome_from_exit(Some(2), b"", b"") {
            QuickScanOutcome::Failed(message) => {
                assert!(message.contains("code 2"));
                assert!(message.contains("needs your attention"));
                assert!(message.contains("Windows Security"));
            }
            other => panic!("unexpected outcome: {other:?}"),
        }
        match quick_scan_outcome_from_exit(
            Some(2),
            b"\xef\xbb\xbfAccess is denied. (0x80070005)\r\n",
            b"",
        ) {
            QuickScanOutcome::Failed(message) => {
                assert!(message.contains("Access is denied"));
                assert!(message.contains("Run Ferrite as administrator"));
            }
            other => panic!("unexpected outcome: {other:?}"),
        }
        match quick_scan_outcome_from_exit(Some(2), b"stderr detail", b"stdout detail") {
            QuickScanOutcome::Failed(message) => {
                assert!(message.contains("stderr detail"));
                assert!(!message.contains("stdout detail"));
            }
            other => panic!("unexpected outcome: {other:?}"),
        }
        match quick_scan_outcome_from_exit(Some(1), b"", b"Scan failed: no engine\r\n") {
            QuickScanOutcome::Failed(message) => {
                assert!(message.contains("Scan failed: no engine"));
            }
            other => panic!("unexpected outcome: {other:?}"),
        }
        match quick_scan_outcome_from_exit(Some(1), b"", b"") {
            QuickScanOutcome::Failed(message) => assert!(message.contains("exited with code 1")),
            other => panic!("unexpected outcome: {other:?}"),
        }
        match quick_scan_outcome_from_exit(None, b"", b"") {
            QuickScanOutcome::Failed(message) => assert!(message.contains("did not finish")),
            other => panic!("unexpected outcome: {other:?}"),
        }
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

    #[test]
    fn exclusion_arguments_trim_quotes_and_reject_unsafe_text() {
        assert_eq!(
            validate_exclusion_argument("  \"C:\\Games\\My Game\"  ").expect("quoted path"),
            "C:\\Games\\My Game"
        );
        assert_eq!(
            validate_exclusion_argument("  C:\\Games\\Gone  ").expect("missing folder"),
            "C:\\Games\\Gone"
        );
        assert!(validate_exclusion_argument("").is_err());
        assert!(validate_exclusion_argument("   ").is_err());
        assert!(validate_exclusion_argument("\"\"").is_err());
        assert!(validate_exclusion_argument("C:\\Games\nEvil").is_err());
        assert!(validate_exclusion_argument("C:\\Games\r\nEvil").is_err());
        assert!(validate_exclusion_argument("C:\\Games\0Evil").is_err());
        assert!(validate_exclusion_argument("C:\\Games\"Evil").is_err());
        assert!(validate_exclusion_argument(&"a".repeat(32_001)).is_err());
    }

    #[test]
    fn powershell_single_quoting_doubles_apostrophes() {
        assert_eq!(powershell_single_quoted("C:\\Games"), "'C:\\Games'");
        assert_eq!(
            powershell_single_quoted("C:\\Bob's Games"),
            "'C:\\Bob''s Games'"
        );
        assert_eq!(powershell_single_quoted(""), "''");
    }

    #[test]
    fn exclusion_list_parser_handles_null_string_array_and_noise() {
        assert!(parse_exclusion_list("").is_empty());
        assert!(parse_exclusion_list("  null  ").is_empty());
        assert!(parse_exclusion_list("null").is_empty());
        let single = parse_exclusion_list(r#""C:\\Games\\One""#);
        assert_eq!(single, vec!["C:\\Games\\One".to_string()]);
        let many = parse_exclusion_list(
            r#"[" C:\\Games\\One ", "", "C:\\Games\\Two", "C:\\Games\\One", "   "]"#,
        );
        assert_eq!(
            many,
            vec!["C:\\Games\\One".to_string(), "C:\\Games\\Two".to_string()]
        );
        let multi = parse_exclusion_list(r#"["C:\\Games\\One"]"#);
        assert_eq!(multi, vec!["C:\\Games\\One".to_string()]);
        let bom = parse_exclusion_list("\u{feff}[\"C:\\\\Games\\\\One\"]");
        assert_eq!(bom, vec!["C:\\Games\\One".to_string()]);
        assert!(parse_exclusion_list("not json").is_empty());
        assert!(parse_exclusion_list("[1, 2, null]").is_empty());
        assert!(parse_exclusion_list(r#"{"path": "C:\\Games"}"#).is_empty());
    }

    #[test]
    fn exclusion_folder_requires_existing_non_root_directory() {
        let unique = format!(
            "ferrite-security-test-exclusion-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        );
        let root = std::env::temp_dir().join(unique);
        let folder = root.join("My Game");
        let file = root.join("not-a-folder.txt");
        let missing = root.join("Missing Folder");
        std::fs::create_dir_all(&folder).expect("create test folder");
        std::fs::write(&file, b"x").expect("write test file");
        let folder_text = folder.to_string_lossy().into_owned();
        let file_text = file.to_string_lossy().into_owned();
        let missing_text = missing.to_string_lossy().into_owned();

        let quoted = format!("  \"{folder_text}\"  ");
        assert_eq!(
            validate_exclusion_folder(&quoted).expect("quoted folder"),
            folder_text
        );
        let root_text = root.to_string_lossy().into_owned();
        let expected_root = root_text
            .trim_end_matches(|character| character == '\\' || character == '/')
            .to_string();
        assert_eq!(
            validate_exclusion_folder(&root_text).expect("folder"),
            expected_root
        );
        let single_quoted = format!("'{folder_text}'");
        assert_eq!(
            validate_exclusion_folder(&single_quoted).expect("single quoted"),
            folder_text
        );
        assert!(validate_exclusion_folder("").is_err());
        assert!(validate_exclusion_folder("relative\\folder").is_err());
        assert!(validate_exclusion_folder(&missing_text).is_err());
        assert!(validate_exclusion_folder(&file_text).is_err());
        let with_newline = format!("\"{folder_text}\"\nEvil");
        assert!(validate_exclusion_folder(&with_newline).is_err());
        let with_quote = format!("{folder_text}\\\"Evil\"");
        assert!(validate_exclusion_folder(&with_quote).is_err());
        let with_parent = format!("{folder_text}\\..\\Other");
        assert!(validate_exclusion_folder(&with_parent).is_err());
        let with_wildcard = format!("{folder_text}\\*.log");
        assert!(validate_exclusion_folder(&with_wildcard).is_err());
        let with_relative_component = format!("{folder_text}\\sub/../up");
        assert!(validate_exclusion_folder(&with_relative_component).is_err());

        let filesystem_root = std::path::Path::new(&folder_text)
            .ancestors()
            .last()
            .expect("filesystem root")
            .to_string_lossy()
            .into_owned();
        let root_error = validate_exclusion_folder(&filesystem_root).expect_err("root refused");
        assert!(root_error.contains("whole drive") || root_error.contains("filesystem root"));
        #[cfg(windows)]
        {
            let drive = filesystem_root.chars().next().unwrap_or('C');
            let backslash_root = format!("{drive}:\\");
            let slash_root = format!("{drive}:/");
            for text in [backslash_root, slash_root] {
                let error = validate_exclusion_folder(&text).expect_err("drive root refused");
                assert!(error.contains("whole drive") || error.contains("filesystem root"));
            }
        }

        std::fs::remove_file(&file).expect("remove test file");
        std::fs::remove_dir_all(&root).expect("remove test root");
    }

    #[test]
    fn exclusion_scripts_use_safe_env_path_and_expected_cmdlets() {
        #[cfg(windows)]
        {
            assert!(LIST_EXCLUSIONS_SCRIPT.contains("Get-MpPreference"));
            assert!(ADD_EXCLUSION_SCRIPT.contains(
                r"Add-MpPreference -ExclusionPath $env:FERRITE_EXCLUSION_PATH"
            ));
            assert!(REMOVE_EXCLUSION_SCRIPT.contains(
                r"Remove-MpPreference -ExclusionPath $env:FERRITE_EXCLUSION_PATH"
            ));
            assert!(!ADD_EXCLUSION_SCRIPT.contains("C:"));
            assert!(PICK_FOLDER_SCRIPT.contains("FolderBrowserDialog"));
            assert!(PICK_FOLDER_SCRIPT.contains(r"$env:FERRITE_PICKER_INITIAL"));
        }
    }
}
