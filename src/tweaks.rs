//! Safe, reversible Windows tweaks, backups, power plans, and restore points.
//!
//! Every registry change is backed up first: the affected values are stored
//! as JSON and each existing registry branch is exported with `reg.exe` under
//! `%APPDATA%\Ferrite\backups\`. The backup lets the user restore the exact
//! previous state with one click. The module never touches Microsoft Defender,
//! Windows Update, or Microsoft Store settings, services, or policies.
//!
//! All Windows calls are synchronous and are meant to run on UI worker
//! threads. Pure parsers, backup encoding, and state helpers are host-tested;
//! tests never change the real registry or power configuration.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

/// Group shown on the Tweaks & tuning page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TweakGroup {
    Gaming,
    SlowPrivacy,
    Enthusiast,
}

impl TweakGroup {
    pub fn label(self) -> &'static str {
        match self {
            TweakGroup::Gaming => "Gaming",
            TweakGroup::SlowPrivacy => "Slow PCs & Privacy",
            TweakGroup::Enthusiast => "Enthusiast",
        }
    }
}

/// Transparency badges for a tweak.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TweakBadges {
    pub admin: bool,
    pub reboot: bool,
    pub explorer_restart: bool,
    pub desktop_only: bool,
}

#[derive(Clone, Debug)]
pub struct TweakDefinition {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub group: TweakGroup,
    pub badges: TweakBadges,
    pub note: Option<&'static str>,
}

static DEFINITIONS: [TweakDefinition; 9] = [
    TweakDefinition {
        id: "gaming-game-mode",
        name: "Game Mode",
        description: "Lets Windows reduce background activity and prioritize the game you are playing. This is the standard Windows Game Mode switch.",
        group: TweakGroup::Gaming,
        badges: TweakBadges {
            admin: false,
            reboot: false,
            explorer_restart: false,
            desktop_only: false,
        },
        note: Some("Windows treats a missing value as on by default."),
    },
    TweakDefinition {
        id: "gaming-disable-game-dvr",
        name: "Disable Game Bar Background Capture",
        description: "Turns off background game clip capture so Game Bar does not record in the background. Game Bar itself remains installed.",
        group: TweakGroup::Gaming,
        badges: TweakBadges {
            admin: false,
            reboot: false,
            explorer_restart: false,
            desktop_only: false,
        },
        note: None,
    },
    TweakDefinition {
        id: "gaming-hags",
        name: "Hardware-Accelerated GPU Scheduling (HAGS)",
        description: "Lets the GPU manage its own video memory scheduling. Some games gain smoother frame pacing; a few older drivers may behave worse, so revert if you see problems.",
        group: TweakGroup::Gaming,
        badges: TweakBadges {
            admin: true,
            reboot: true,
            explorer_restart: false,
            desktop_only: false,
        },
        note: Some("Needs Administrator rights and a restart. Revert restores your previous value."),
    },
    TweakDefinition {
        id: "gaming-pcie-aspm",
        name: "PCIe Link State Power Management Off",
        description: "Stops PCI Express links from entering low-power states on the active power plan. This can lower device latency and slightly raise idle power use.",
        group: TweakGroup::Gaming,
        badges: TweakBadges {
            admin: true,
            reboot: false,
            explorer_restart: false,
            desktop_only: true,
        },
        note: Some("Desktop PCs only. Laptops and battery-powered systems should keep PCIe power saving on."),
    },
    TweakDefinition {
        id: "slow-telemetry-ad-id",
        name: "Disable Optional Telemetry & Advertising ID",
        description: "Sets the telemetry policy to the lowest level and turns off the per-user advertising ID used for personalized ads. Required diagnostic data, security updates, and Defender stay untouched.",
        group: TweakGroup::SlowPrivacy,
        badges: TweakBadges {
            admin: true,
            reboot: false,
            explorer_restart: false,
            desktop_only: false,
        },
        note: Some("Needs Administrator rights for the policy key. Security and required diagnostic data remain on."),
    },
    TweakDefinition {
        id: "slow-widgets-tips",
        name: "Disable Taskbar Widgets & Start/Lock Screen Tips",
        description: "Turns off the taskbar Widgets button, Start menu suggestions, Windows tips, and lock screen fun facts and tips. Existing files and apps are unchanged.",
        group: TweakGroup::SlowPrivacy,
        badges: TweakBadges {
            admin: false,
            reboot: false,
            explorer_restart: true,
            desktop_only: false,
        },
        note: Some("Restart Explorer or sign out to refresh the taskbar."),
    },
    TweakDefinition {
        id: "slow-copilot-recall",
        name: "Disable Copilot & Recall Snapshots",
        description: "Sets policy keys that turn off Windows Copilot and Recall snapshot analysis on builds that support these policies. Unsupported Windows builds simply ignore the keys.",
        group: TweakGroup::SlowPrivacy,
        badges: TweakBadges {
            admin: true,
            reboot: false,
            explorer_restart: true,
            desktop_only: false,
        },
        note: Some("Needs Administrator rights for the Recall policy. Windows 10 and older Windows 11 builds ignore unsupported keys."),
    },
    TweakDefinition {
        id: "slow-visual-effects",
        name: "Visual Effects Performance Preset",
        description: "Turns off window animations, drag-full-windows, taskbar animations, and Aero Peek while keeping font smoothing and ClearType enabled. This is a custom performance preset, not a blanket best-performance switch.",
        group: TweakGroup::SlowPrivacy,
        badges: TweakBadges {
            admin: false,
            reboot: false,
            explorer_restart: true,
            desktop_only: false,
        },
        note: Some("Font smoothing stays on. Sign out or restart Explorer to apply every effect."),
    },
    TweakDefinition {
        id: "enthusiast-classic-context-menu",
        name: "Classic Windows 10 Right-Click Context Menu",
        description: "Brings back the full Windows 10 style right-click menu on Windows 11. Windows 10 ignores this key. Revert removes the key and restores the original state.",
        group: TweakGroup::Enthusiast,
        badges: TweakBadges {
            admin: false,
            reboot: false,
            explorer_restart: true,
            desktop_only: false,
        },
        note: Some("Restart Explorer after applying or reverting."),
    },
];

/// All tweak definitions in display order.
pub fn definitions() -> &'static [TweakDefinition] {
    &DEFINITIONS
}

/// State of one tweak as read from Windows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TweakState {
    pub id: String,
    pub applied: bool,
    pub can_revert: bool,
    pub detail: String,
}

/// Result of applying or reverting a tweak.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TweakOutcome {
    pub message: String,
    pub needs_reboot: bool,
    pub needs_explorer_restart: bool,
    pub backup_path: Option<PathBuf>,
}

/// System Protection state used to explain whether a checkpoint can be made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProtectionStatus {
    pub enabled: Option<bool>,
    pub detail: String,
}

/// One Windows power plan from `powercfg /list`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PowerPlan {
    pub guid: String,
    pub name: String,
    pub active: bool,
}

const ULTIMATE_PERFORMANCE_GUID: &str = "e9a42b02-d5df-448d-aa00-03f14749eb61";
const RESTORE_POINT_DESCRIPTION: &str = "Ferrite Pre-Tweak";
const CLASSIC_CONTEXT_PARENT: &str = "Software\\Classes\\CLSID\\{86ca1aa0-34aa-4e8b-a509-50c905bae2a2}";
const CLASSIC_CONTEXT_KEY: &str =
    "Software\\Classes\\CLSID\\{86ca1aa0-34aa-4e8b-a509-50c905bae2a2}\\InprocServer32";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RegHive {
    Hkcu,
    Hklm,
}

impl RegHive {
    fn label(self) -> &'static str {
        match self {
            RegHive::Hkcu => "HKCU",
            RegHive::Hklm => "HKLM",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text {
            "HKCU" => Some(RegHive::Hkcu),
            "HKLM" => Some(RegHive::Hklm),
            _ => None,
        }
    }
}

/// Lossless registry value data used by backups.
#[derive(Clone, Debug, PartialEq, Eq)]
enum RegData {
    Sz(String),
    ExpandSz(String),
    Dword(u32),
    Qword(u64),
    Binary(Vec<u8>),
    MultiSz(Vec<String>),
}

impl RegData {
    fn type_name(&self) -> &'static str {
        match self {
            RegData::Sz(_) => "REG_SZ",
            RegData::ExpandSz(_) => "REG_EXPAND_SZ",
            RegData::Dword(_) => "REG_DWORD",
            RegData::Qword(_) => "REG_QWORD",
            RegData::Binary(_) => "REG_BINARY",
            RegData::MultiSz(_) => "REG_MULTI_SZ",
        }
    }
}

fn utf16le_bytes(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() * 2);
    for unit in text.encode_utf16() {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out
}

fn utf16le_nul_bytes(text: &str) -> Vec<u8> {
    let mut out = utf16le_bytes(text);
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

fn decode_utf16le(bytes: &[u8], trim_trailing_nuls: bool) -> Result<String, String> {
    if bytes.len() % 2 != 0 {
        return Err("Registry text data has an odd byte length.".to_string());
    }
    let words: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    let mut text = String::from_utf16_lossy(&words);
    if trim_trailing_nuls {
        while text.ends_with('\0') {
            text.pop();
        }
    }
    Ok(text)
}

fn encode_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

fn decode_hex(text: &str) -> Result<Vec<u8>, String> {
    if !text.is_ascii() || text.len() % 2 != 0 {
        return Err("Binary backup data is not valid hexadecimal.".to_string());
    }
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    let mut index = 0;
    while index < bytes.len() {
        let pair = std::str::from_utf8(&bytes[index..index + 2])
            .map_err(|_| "Binary backup data is not valid hexadecimal.".to_string())?;
        let value = u8::from_str_radix(pair, 16)
            .map_err(|_| "Binary backup data is not valid hexadecimal.".to_string())?;
        out.push(value);
        index += 2;
    }
    Ok(out)
}

fn encode_reg_data(data: &RegData) -> Vec<u8> {
    match data {
        RegData::Sz(text) | RegData::ExpandSz(text) => utf16le_nul_bytes(text),
        RegData::Dword(value) => value.to_le_bytes().to_vec(),
        RegData::Qword(value) => value.to_le_bytes().to_vec(),
        RegData::Binary(bytes) => bytes.clone(),
        RegData::MultiSz(items) => {
            if items.is_empty() {
                return vec![0, 0, 0, 0];
            }
            let mut out = Vec::new();
            for item in items {
                out.extend_from_slice(&utf16le_nul_bytes(item));
            }
            out.extend_from_slice(&[0, 0]);
            out
        }
    }
}

fn decode_reg_data(type_name: &str, bytes: &[u8]) -> Result<RegData, String> {
    match type_name {
        "REG_SZ" => Ok(RegData::Sz(decode_utf16le(bytes, true)?)),
        "REG_EXPAND_SZ" => Ok(RegData::ExpandSz(decode_utf16le(bytes, true)?)),
        "REG_DWORD" => {
            if bytes.len() != 4 {
                return Err("REG_DWORD backup data must be 4 bytes.".to_string());
            }
            Ok(RegData::Dword(u32::from_le_bytes([
                bytes[0], bytes[1], bytes[2], bytes[3],
            ])))
        }
        "REG_QWORD" => {
            if bytes.len() != 8 {
                return Err("REG_QWORD backup data must be 8 bytes.".to_string());
            }
            Ok(RegData::Qword(u64::from_le_bytes([
                bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
            ])))
        }
        "REG_BINARY" => Ok(RegData::Binary(bytes.to_vec())),
        "REG_MULTI_SZ" => {
            if bytes.len() % 2 != 0 {
                return Err("REG_MULTI_SZ backup data has an odd byte length.".to_string());
            }
            let mut words: Vec<u16> = bytes
                .chunks_exact(2)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .collect();
            while words.last() == Some(&0) {
                words.pop();
            }
            if words.is_empty() {
                return Ok(RegData::MultiSz(Vec::new()));
            }
            let mut items = Vec::new();
            let mut current: Vec<u16> = Vec::new();
            for word in words {
                if word == 0 {
                    items.push(String::from_utf16_lossy(&current));
                    current.clear();
                } else {
                    current.push(word);
                }
            }
            if !current.is_empty() {
                items.push(String::from_utf16_lossy(&current));
            }
            Ok(RegData::MultiSz(items))
        }
        _ => Err("Unsupported registry value type in backup.".to_string()),
    }
}

fn reg_data_to_json(data: &RegData) -> (&'static str, Value) {
    match data {
        RegData::Sz(text) | RegData::ExpandSz(text) => (data.type_name(), json!(text)),
        RegData::Dword(value) => (data.type_name(), json!(value)),
        RegData::Qword(value) => (data.type_name(), json!(value)),
        RegData::Binary(bytes) => (data.type_name(), json!(encode_hex(bytes))),
        RegData::MultiSz(items) => (data.type_name(), json!(items)),
    }
}

fn reg_data_from_json(type_name: &str, value: &Value) -> Result<RegData, String> {
    match type_name {
        "REG_SZ" => value
            .as_str()
            .map(|text| RegData::Sz(text.to_string()))
            .ok_or_else(|| "REG_SZ backup data must be a string.".to_string()),
        "REG_EXPAND_SZ" => value
            .as_str()
            .map(|text| RegData::ExpandSz(text.to_string()))
            .ok_or_else(|| "REG_EXPAND_SZ backup data must be a string.".to_string()),
        "REG_DWORD" => {
            let number = value
                .as_u64()
                .ok_or_else(|| "REG_DWORD backup data must be a number.".to_string())?;
            u32::try_from(number)
                .map(RegData::Dword)
                .map_err(|_| "REG_DWORD backup data is out of range.".to_string())
        }
        "REG_QWORD" => value
            .as_u64()
            .map(RegData::Qword)
            .ok_or_else(|| "REG_QWORD backup data must be a non-negative number.".to_string()),
        "REG_BINARY" => value
            .as_str()
            .ok_or_else(|| "REG_BINARY backup data must be hexadecimal text.".to_string())
            .and_then(decode_hex)
            .map(RegData::Binary),
        "REG_MULTI_SZ" => {
            let array = value
                .as_array()
                .ok_or_else(|| "REG_MULTI_SZ backup data must be a list.".to_string())?;
            let mut items = Vec::with_capacity(array.len());
            for item in array {
                items.push(
                    item.as_str()
                        .ok_or_else(|| "REG_MULTI_SZ entries must be strings.".to_string())?
                        .to_string(),
                );
            }
            Ok(RegData::MultiSz(items))
        }
        other => Err(format!("Unsupported registry value type in backup: {other}")),
    }
}

fn describe_reg_data(data: &RegData) -> String {
    match data {
        RegData::Sz(text) | RegData::ExpandSz(text) => format!("\"{text}\""),
        RegData::Dword(value) => value.to_string(),
        RegData::Qword(value) => value.to_string(),
        RegData::Binary(bytes) => format!("{} bytes", bytes.len()),
        RegData::MultiSz(items) => format!("{} items", items.len()),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RegistrySnapshot {
    hive: RegHive,
    key_path: String,
    value_name: String,
    key_existed: bool,
    existed: bool,
    data: Option<RegData>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct BranchSnapshot {
    hive: RegHive,
    key_path: String,
    existed: bool,
    reg_file: Option<String>,
    reg_error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PowerSnapshot {
    scheme_guid: String,
    ac: Option<u32>,
    dc: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum BackupPayload {
    Registry {
        branches: Vec<BranchSnapshot>,
        values: Vec<RegistrySnapshot>,
    },
    Power {
        aspm: PowerSnapshot,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct BackupDocument {
    tweak_id: String,
    tweak_name: String,
    exported_at_unix: u64,
    exported_at: String,
    payload: BackupPayload,
}

fn value_str<'a>(value: &'a Value, key: &str) -> Result<&'a str, String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("Backup field \"{key}\" is missing or not text."))
}

fn value_bool(value: &Value, key: &str) -> Result<bool, String> {
    value
        .get(key)
        .and_then(Value::as_bool)
        .ok_or_else(|| format!("Backup field \"{key}\" is missing or not true/false."))
}

fn optional_u32(value: &Value, key: &str) -> Result<Option<u32>, String> {
    match value.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(item) => item
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .map(Some)
            .ok_or_else(|| format!("Backup field \"{key}\" is not a valid number.")),
    }
}

impl BackupDocument {
    fn to_json(&self) -> Value {
        let mut root = json!({
            "version": 1,
            "tweak_id": self.tweak_id,
            "tweak_name": self.tweak_name,
            "exported_at_unix": self.exported_at_unix,
            "exported_at": self.exported_at,
        });
        match &self.payload {
            BackupPayload::Registry { branches, values } => {
                root["kind"] = json!("registry");
                root["branches"] = Value::Array(
                    branches
                        .iter()
                        .map(|branch| {
                            json!({
                                "hive": branch.hive.label(),
                                "key_path": branch.key_path,
                                "existed": branch.existed,
                                "reg_file": branch.reg_file,
                                "reg_error": branch.reg_error,
                            })
                        })
                        .collect(),
                );
                root["values"] = Value::Array(
                    values
                        .iter()
                        .map(|snapshot| {
                            let (value_type, data) = match &snapshot.data {
                                Some(data) => {
                                    let (type_name, value) = reg_data_to_json(data);
                                    (Some(type_name), value)
                                }
                                None => (None, Value::Null),
                            };
                            json!({
                                "hive": snapshot.hive.label(),
                                "key_path": snapshot.key_path,
                                "value_name": snapshot.value_name,
                                "key_existed": snapshot.key_existed,
                                "existed": snapshot.existed,
                                "value_type": value_type,
                                "data": data,
                            })
                        })
                        .collect(),
                );
            }
            BackupPayload::Power { aspm } => {
                root["kind"] = json!("powercfg");
                root["power"] = json!({
                    "scheme_guid": aspm.scheme_guid,
                    "ac": aspm.ac,
                    "dc": aspm.dc,
                });
            }
        }
        root
    }

    fn from_json(value: &Value) -> Result<Self, String> {
        let version = value
            .get("version")
            .and_then(Value::as_u64)
            .ok_or_else(|| "Backup file has no version.".to_string())?;
        if version != 1 {
            return Err(format!("Unsupported backup version {version}."));
        }
        let tweak_id = value_str(value, "tweak_id")?.to_string();
        let tweak_name = value_str(value, "tweak_name")?.to_string();
        let exported_at_unix = value
            .get("exported_at_unix")
            .and_then(Value::as_u64)
            .ok_or_else(|| "Backup file has no export time.".to_string())?;
        let exported_at = value_str(value, "exported_at")?.to_string();
        let payload = match value_str(value, "kind")? {
            "registry" => {
                let branch_values = value
                    .get("branches")
                    .and_then(Value::as_array)
                    .ok_or_else(|| "Backup file has no branch list.".to_string())?;
                let mut branches = Vec::with_capacity(branch_values.len());
                for item in branch_values {
                    let hive = RegHive::parse(value_str(item, "hive")?)
                        .ok_or_else(|| "Backup file has an unknown registry hive.".to_string())?;
                    branches.push(BranchSnapshot {
                        hive,
                        key_path: value_str(item, "key_path")?.to_string(),
                        existed: value_bool(item, "existed")?,
                        reg_file: item
                            .get("reg_file")
                            .and_then(Value::as_str)
                            .map(str::to_string),
                        reg_error: item
                            .get("reg_error")
                            .and_then(Value::as_str)
                            .map(str::to_string),
                    });
                }
                let value_items = value
                    .get("values")
                    .and_then(Value::as_array)
                    .ok_or_else(|| "Backup file has no value list.".to_string())?;
                let mut values = Vec::with_capacity(value_items.len());
                for item in value_items {
                    let hive = RegHive::parse(value_str(item, "hive")?)
                        .ok_or_else(|| "Backup file has an unknown registry hive.".to_string())?;
                    let key_existed = value_bool(item, "key_existed")?;
                    let existed = value_bool(item, "existed")?;
                    let data = if existed {
                        let type_name = value_str(item, "value_type")?;
                        let raw = item
                            .get("data")
                            .ok_or_else(|| "Backup value is missing data.".to_string())?;
                        Some(reg_data_from_json(type_name, raw)?)
                    } else {
                        None
                    };
                    values.push(RegistrySnapshot {
                        hive,
                        key_path: value_str(item, "key_path")?.to_string(),
                        value_name: value_str(item, "value_name")?.to_string(),
                        key_existed,
                        existed,
                        data,
                    });
                }
                BackupPayload::Registry { branches, values }
            }
            "powercfg" => {
                let power = value
                    .get("power")
                    .ok_or_else(|| "Backup file has no power setting data.".to_string())?;
                BackupPayload::Power {
                    aspm: PowerSnapshot {
                        scheme_guid: value_str(power, "scheme_guid")?.to_string(),
                        ac: optional_u32(power, "ac")?,
                        dc: optional_u32(power, "dc")?,
                    },
                }
            }
            other => return Err(format!("Unsupported backup kind: {other}")),
        };
        Ok(Self {
            tweak_id,
            tweak_name,
            exported_at_unix,
            exported_at,
            payload,
        })
    }

    fn to_json_string(&self) -> Result<String, String> {
        serde_json::to_string_pretty(&self.to_json())
            .map_err(|_| "Could not encode the backup file.".to_string())
    }

    fn from_json_str(text: &str) -> Result<Self, String> {
        let value: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
            .map_err(|_| "The backup file is not valid JSON.".to_string())?;
        Self::from_json(&value)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RegPlan {
    hive: RegHive,
    key: &'static str,
    value: &'static str,
    desired: RegData,
}

fn dword_plan(hive: RegHive, key: &'static str, value: &'static str, number: u32) -> RegPlan {
    RegPlan {
        hive,
        key,
        value,
        desired: RegData::Dword(number),
    }
}

fn sz_plan(hive: RegHive, key: &'static str, value: &'static str, text: &str) -> RegPlan {
    RegPlan {
        hive,
        key,
        value,
        desired: RegData::Sz(text.to_string()),
    }
}

fn registry_plans(id: &str) -> Option<Vec<RegPlan>> {
    let plans = match id {
        "gaming-game-mode" => vec![dword_plan(
            RegHive::Hkcu,
            "Software\\Microsoft\\GameBar",
            "AllowAutoGameMode",
            1,
        )],
        "gaming-disable-game-dvr" => vec![
            dword_plan(
                RegHive::Hkcu,
                "System\\GameConfigStore",
                "GameDVR_Enabled",
                0,
            ),
            dword_plan(
                RegHive::Hkcu,
                "Software\\Microsoft\\Windows\\CurrentVersion\\GameDVR",
                "AppCaptureEnabled",
                0,
            ),
        ],
        "gaming-hags" => vec![dword_plan(
            RegHive::Hklm,
            "SYSTEM\\CurrentControlSet\\Control\\GraphicsDrivers",
            "HwSchMode",
            2,
        )],
        "slow-telemetry-ad-id" => vec![
            dword_plan(
                RegHive::Hklm,
                "SOFTWARE\\Policies\\Microsoft\\Windows\\DataCollection",
                "AllowTelemetry",
                0,
            ),
            dword_plan(
                RegHive::Hkcu,
                "Software\\Microsoft\\Windows\\CurrentVersion\\AdvertisingInfo",
                "Enabled",
                0,
            ),
        ],
        "slow-widgets-tips" => vec![
            dword_plan(
                RegHive::Hkcu,
                "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced",
                "TaskbarDa",
                0,
            ),
            dword_plan(
                RegHive::Hkcu,
                "Software\\Microsoft\\Windows\\CurrentVersion\\ContentDeliveryManager",
                "SubscribedContent-338388Enabled",
                0,
            ),
            dword_plan(
                RegHive::Hkcu,
                "Software\\Microsoft\\Windows\\CurrentVersion\\ContentDeliveryManager",
                "SubscribedContent-338389Enabled",
                0,
            ),
            dword_plan(
                RegHive::Hkcu,
                "Software\\Microsoft\\Windows\\CurrentVersion\\ContentDeliveryManager",
                "RotatingLockScreenOverlayEnabled",
                0,
            ),
        ],
        "slow-copilot-recall" => vec![
            dword_plan(
                RegHive::Hkcu,
                "Software\\Policies\\Microsoft\\Windows\\WindowsCopilot",
                "TurnOffWindowsCopilot",
                1,
            ),
            dword_plan(
                RegHive::Hkcu,
                "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced",
                "ShowCopilotButton",
                0,
            ),
            dword_plan(
                RegHive::Hklm,
                "SOFTWARE\\Policies\\Microsoft\\Windows\\WindowsAI",
                "DisableAIDataAnalysis",
                1,
            ),
        ],
        "slow-visual-effects" => vec![
            dword_plan(
                RegHive::Hkcu,
                "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\VisualEffects",
                "VisualFXSetting",
                3,
            ),
            sz_plan(
                RegHive::Hkcu,
                "Control Panel\\Desktop",
                "FontSmoothing",
                "2",
            ),
            dword_plan(
                RegHive::Hkcu,
                "Control Panel\\Desktop",
                "FontSmoothingType",
                2,
            ),
            sz_plan(
                RegHive::Hkcu,
                "Control Panel\\Desktop",
                "DragFullWindows",
                "0",
            ),
            sz_plan(
                RegHive::Hkcu,
                "Control Panel\\Desktop\\WindowMetrics",
                "MinAnimate",
                "0",
            ),
            dword_plan(
                RegHive::Hkcu,
                "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced",
                "TaskbarAnimations",
                0,
            ),
            dword_plan(
                RegHive::Hkcu,
                "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced",
                "ListviewAlphaSelect",
                0,
            ),
            dword_plan(
                RegHive::Hkcu,
                "Software\\Microsoft\\Windows\\DWM",
                "EnableAeroPeek",
                0,
            ),
        ],
        "enthusiast-classic-context-menu" => vec![RegPlan {
            hive: RegHive::Hkcu,
            key: CLASSIC_CONTEXT_KEY,
            value: "",
            desired: RegData::Sz(String::new()),
        }],
        _ => return None,
    };
    Some(plans)
}

/// Registry branches exported before a tweak runs, primary branch first.
fn registry_branches(id: &str, plans: &[RegPlan]) -> Vec<(RegHive, &'static str)> {
    if id == "enthusiast-classic-context-menu" {
        return vec![(RegHive::Hkcu, CLASSIC_CONTEXT_PARENT)];
    }
    let mut out: Vec<(RegHive, &'static str)> = Vec::new();
    for plan in plans {
        if !out.iter().any(|(hive, key)| *hive == plan.hive && *key == plan.key) {
            out.push((plan.hive, plan.key));
        }
    }
    out
}

fn definition(id: &str) -> Option<&'static TweakDefinition> {
    DEFINITIONS.iter().find(|definition| definition.id == id)
}

/// True when a tweak needs Administrator rights.
fn needs_admin(id: &str) -> bool {
    if id == "gaming-pcie-aspm" {
        return true;
    }
    registry_plans(id)
        .map(|plans| plans.iter().any(|plan| plan.hive == RegHive::Hklm))
        .unwrap_or(false)
}

// --- Local paths and activity log ---

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// Folder that holds timestamped tweak backups: `%APPDATA%\Ferrite\backups`.
/// The folder is created when a backup is written.
pub fn backup_dir() -> Option<PathBuf> {
    env_path("APPDATA").map(|base| base.join("Ferrite").join("backups"))
}

/// Path of the local activity log: `%LOCALAPPDATA%\Ferrite\activity.log`.
pub fn activity_log_path() -> Option<PathBuf> {
    env_path("LOCALAPPDATA").map(|base| base.join("Ferrite").join("activity.log"))
}

fn sanitize_activity_message(message: &str) -> String {
    let cleaned = message.split_whitespace().collect::<Vec<_>>().join(" ");
    cleaned.chars().take(500).collect()
}

/// Format one timestamped activity line.
fn format_activity_entry(secs: u64, message: &str) -> String {
    format!(
        "{} | {}",
        crate::util::display_timestamp_for_secs(secs),
        sanitize_activity_message(message)
    )
}

fn append_activity_to(path: &Path, message: &str, secs: u64) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("Could not create the activity log folder: {error}"))?;
    }
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|error| format!("Could not open the activity log: {error}"))?;
    writeln!(file, "{}", format_activity_entry(secs, message))
        .map_err(|error| format!("Could not write the activity log: {error}"))
}

/// Append a timestamped line to the local activity log.
pub fn append_activity(line: &str) -> Result<(), String> {
    let path = activity_log_path()
        .ok_or_else(|| "Could not find %LOCALAPPDATA% for the activity log.".to_string())?;
    append_activity_to(&path, line, crate::util::now_unix_secs())
}

fn read_activity_from(path: &Path, limit: usize) -> Vec<String> {
    if limit == 0 {
        return Vec::new();
    }
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    text.lines()
        .rev()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .take(limit)
        .map(str::to_string)
        .collect()
}

/// Read recent activity log entries, newest first.
pub fn read_activity(limit: usize) -> Vec<String> {
    activity_log_path()
        .map(|path| read_activity_from(&path, limit))
        .unwrap_or_default()
}

fn log_best_effort(message: &str) -> Option<String> {
    append_activity(message)
        .err()
        .map(|error| format!("The activity log could not be written: {error}"))
}

// --- Backup file helpers ---

fn latest_backup_in_dir(dir: &Path, id: &str) -> Option<PathBuf> {
    let prefix = format!("tweak-{id}-");
    let mut best: Option<((u64, String), PathBuf)> = None;
    for entry in fs::read_dir(dir).ok()?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with(&prefix) || !name.ends_with(".json") {
            continue;
        }
        let stem = &name[prefix.len()..name.len() - ".json".len()];
        let (stamp, suffix) = match stem.split_once('-') {
            Some((stamp, suffix)) => (stamp, suffix.to_string()),
            None => (stem, String::new()),
        };
        if stamp.is_empty() || !stamp.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let Ok(seconds) = stamp.parse::<u64>() else {
            continue;
        };
        let key = (seconds, suffix);
        if best
            .as_ref()
            .map(|(best_key, _)| key > *best_key)
            .unwrap_or(true)
        {
            best = Some((key, entry.path()));
        }
    }
    best.map(|(_, path)| path)
}

fn latest_backup_path(id: &str) -> Option<PathBuf> {
    latest_backup_in_dir(&backup_dir()?, id)
}

fn unique_backup_base(dir: &Path, id: &str, secs: u64) -> String {
    for attempt in 0u32..1000 {
        let suffix = if attempt == 0 {
            String::new()
        } else {
            format!("-{attempt}")
        };
        let base = format!("tweak-{id}-{secs}{suffix}");
        let json_path = dir.join(format!("{base}.json"));
        let reg_path = dir.join(format!("{base}-branch0.reg"));
        if !json_path.exists() && !reg_path.exists() {
            return base;
        }
    }
    format!("tweak-{id}-{secs}-{}", crate::util::now_unix_secs())
}

fn write_backup_document(dir: &Path, base: &str, doc: &BackupDocument) -> Result<PathBuf, String> {
    fs::create_dir_all(dir)
        .map_err(|error| format!("Could not create the backups folder: {error}"))?;
    let path = dir.join(format!("{base}.json"));
    let temp = dir.join(format!("{base}.json.tmp"));
    fs::write(&temp, doc.to_json_string()?)
        .map_err(|error| format!("Could not write the backup file: {error}"))?;
    if let Err(error) = fs::rename(&temp, &path) {
        let _ = fs::remove_file(&temp);
        return Err(format!("Could not save the backup file: {error}"));
    }
    Ok(path)
}

fn load_backup_document(path: &Path) -> Result<BackupDocument, String> {
    let text = fs::read_to_string(path)
        .map_err(|error| format!("Could not read the backup file: {error}"))?;
    BackupDocument::from_json_str(&text)
}

fn consume_backup(path: &Path) -> Result<(), String> {
    let mut destination_os = path.as_os_str().to_os_string();
    destination_os.push(".reverted");
    let mut destination = PathBuf::from(destination_os);
    let mut suffix = 1u32;
    while destination.exists() {
        let mut next = path.as_os_str().to_os_string();
        next.push(format!(".reverted-{suffix}"));
        destination = PathBuf::from(next);
        suffix += 1;
    }
    match fs::rename(path, &destination) {
        Ok(()) => Ok(()),
        Err(rename_error) => match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(_) => Err(format!(
                "Could not mark the backup file as reverted: {rename_error}"
            )),
        },
    }
}

// --- Power plan and ASPM parsing (pure) ---

fn is_valid_guid(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    for (index, byte) in bytes.iter().enumerate() {
        if matches!(index, 8 | 13 | 18 | 23) {
            if *byte != b'-' {
                return false;
            }
        } else if !byte.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

fn normalize_guid(input: &str) -> Option<String> {
    let trimmed = input
        .trim()
        .trim_matches(|c| c == '{' || c == '}')
        .to_ascii_lowercase();
    if is_valid_guid(&trimmed) {
        Some(trimmed)
    } else {
        None
    }
}

struct ParsedPlanLine {
    guid: String,
    name: String,
    active: bool,
}

fn parse_plan_line(line: &str) -> Option<ParsedPlanLine> {
    let guid = line
        .split(|c: char| c.is_whitespace() || c == '(' || c == ')')
        .find_map(|token| normalize_guid(token))?;
    let name = match (line.find('('), line.rfind(')')) {
        (Some(start), Some(end)) if end > start => line[start + 1..end].trim().to_string(),
        _ => String::new(),
    };
    let name = if name.is_empty() {
        "Power plan".to_string()
    } else {
        name
    };
    let active = match line.rfind(')') {
        Some(end) => line[end + 1..].contains('*'),
        None => line.trim_end().ends_with('*'),
    };
    Some(ParsedPlanLine {
        guid,
        name,
        active,
    })
}

fn parse_powercfg_list(output: &str) -> Vec<PowerPlan> {
    let mut plans = Vec::new();
    for line in output.lines() {
        let Some(parsed) = parse_plan_line(line) else {
            continue;
        };
        if plans
            .iter()
            .any(|plan: &PowerPlan| plan.guid == parsed.guid)
        {
            continue;
        }
        plans.push(PowerPlan {
            guid: parsed.guid,
            name: parsed.name,
            active: parsed.active,
        });
    }
    plans
}

fn parse_active_scheme(output: &str) -> Option<String> {
    output.lines().find_map(|line| parse_plan_line(line).map(|p| p.guid))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct AspmState {
    ac: Option<u32>,
    dc: Option<u32>,
}

fn parse_power_number(raw: &str) -> Option<u32> {
    let trimmed = raw.trim();
    if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        u32::from_str_radix(hex, 16).ok()
    } else {
        trimmed.parse::<u32>().ok()
    }
}

fn parse_aspm_query(output: &str) -> AspmState {
    let mut state = AspmState::default();
    for line in output.lines() {
        let lower = line.to_ascii_lowercase();
        let value = line.rsplit(':').next().and_then(parse_power_number);
        if lower.contains("current ac") && lower.contains("index") {
            if let Some(value) = value {
                state.ac = Some(value);
            }
        } else if lower.contains("current dc") && lower.contains("index") {
            if let Some(value) = value {
                state.dc = Some(value);
            }
        }
    }
    state
}

// --- System Protection evaluation (pure) ---

fn evaluate_protection(
    policy_disable_sr: Option<u32>,
    current_disable_sr: Option<u32>,
    rp_session_interval: Option<u32>,
) -> Option<bool> {
    if policy_disable_sr == Some(1) || current_disable_sr == Some(1) {
        return Some(false);
    }
    match rp_session_interval {
        Some(value) if value >= 1 => Some(true),
        // A zero session interval can appear even when System Protection is on,
        // so report unknown instead of blocking a valid Checkpoint-Computer run.
        _ => None,
    }
}

// --- Windows-only registry, commands, and actions ---

#[cfg(windows)]
mod windows_impl {
    use super::*;
    use std::ffi::OsStr;
    use std::io::Read;
    use std::process::{Command, Stdio};
    use std::thread;
    use std::time::{Duration, Instant};

    use winreg::enums::{
        RegType, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_SET_VALUE, REG_BINARY,
        REG_DWORD, REG_EXPAND_SZ, REG_MULTI_SZ, REG_QWORD, REG_SZ,
    };
    use winreg::{RegKey, RegValue};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const CMD_TIMEOUT: Duration = Duration::from_secs(45);
    const RESTORE_POINT_TIMEOUT: Duration = Duration::from_secs(180);
    const RESTART_EXPLORER_TIMEOUT: Duration = Duration::from_secs(30);

    fn root_key(hive: RegHive) -> RegKey {
        match hive {
            RegHive::Hkcu => RegKey::predef(HKEY_CURRENT_USER),
            RegHive::Hklm => RegKey::predef(HKEY_LOCAL_MACHINE),
        }
    }

    fn full_reg_path(hive: RegHive, key_path: &str) -> String {
        format!("{}\\{}", hive.label(), key_path)
    }

    fn is_not_found(error: &std::io::Error) -> bool {
        use std::io::ErrorKind;
        error.kind() == ErrorKind::NotFound || error.raw_os_error() == Some(2)
    }

    fn io_reason(error: &std::io::Error, hive: RegHive) -> String {
        use std::io::ErrorKind;
        if matches!(
            error.kind(),
            ErrorKind::PermissionDenied | ErrorKind::Other
        ) && error.raw_os_error() == Some(5)
        {
            return "Access was denied. Run Ferrite as administrator and try again.".to_string();
        }
        if error.kind() == ErrorKind::PermissionDenied {
            return if hive == RegHive::Hklm {
                "Access was denied. Run Ferrite as administrator and try again.".to_string()
            } else {
                "Access was denied.".to_string()
            };
        }
        error.to_string()
    }

    fn reg_type_name(reg_type: &RegType) -> Option<&'static str> {
        if *reg_type == REG_SZ {
            Some("REG_SZ")
        } else if *reg_type == REG_EXPAND_SZ {
            Some("REG_EXPAND_SZ")
        } else if *reg_type == REG_DWORD {
            Some("REG_DWORD")
        } else if *reg_type == REG_QWORD {
            Some("REG_QWORD")
        } else if *reg_type == REG_BINARY {
            Some("REG_BINARY")
        } else if *reg_type == REG_MULTI_SZ {
            Some("REG_MULTI_SZ")
        } else {
            None
        }
    }

    fn reg_type_from_name(name: &str) -> Option<RegType> {
        match name {
            "REG_SZ" => Some(REG_SZ),
            "REG_EXPAND_SZ" => Some(REG_EXPAND_SZ),
            "REG_DWORD" => Some(REG_DWORD),
            "REG_QWORD" => Some(REG_QWORD),
            "REG_BINARY" => Some(REG_BINARY),
            "REG_MULTI_SZ" => Some(REG_MULTI_SZ),
            _ => None,
        }
    }

    fn raw_to_data(raw: &RegValue) -> Result<RegData, String> {
        let type_name = reg_type_name(&raw.vtype)
            .ok_or_else(|| "Registry value uses an unsupported data type.".to_string())?;
        decode_reg_data(type_name, &raw.bytes)
    }

    fn data_to_raw(data: &RegData) -> RegValue {
        let type_name = data.type_name();
        let vtype = reg_type_from_name(type_name).unwrap_or(REG_BINARY);
        RegValue {
            bytes: encode_reg_data(data),
            vtype,
        }
    }

    fn branch_exists(hive: RegHive, key_path: &str) -> bool {
        root_key(hive)
            .open_subkey_with_flags(key_path, KEY_READ)
            .is_ok()
    }

    fn read_snapshot(
        hive: RegHive,
        key_path: &str,
        value_name: &str,
    ) -> Result<RegistrySnapshot, String> {
        let full = full_reg_path(hive, key_path);
        match root_key(hive).open_subkey_with_flags(key_path, KEY_READ) {
            Err(error) if is_not_found(&error) => Ok(RegistrySnapshot {
                hive,
                key_path: key_path.to_string(),
                value_name: value_name.to_string(),
                key_existed: false,
                existed: false,
                data: None,
            }),
            Err(error) => Err(format!(
                "Could not read {full}: {}",
                io_reason(&error, hive)
            )),
            Ok(key) => match key.get_raw_value(value_name) {
                Ok(raw) => {
                    let data = raw_to_data(&raw).map_err(|error| {
                        format!("Could not back up the value in {full}: {error}")
                    })?;
                    Ok(RegistrySnapshot {
                        hive,
                        key_path: key_path.to_string(),
                        value_name: value_name.to_string(),
                        key_existed: true,
                        existed: true,
                        data: Some(data),
                    })
                }
                Err(error) if is_not_found(&error) => Ok(RegistrySnapshot {
                    hive,
                    key_path: key_path.to_string(),
                    value_name: value_name.to_string(),
                    key_existed: true,
                    existed: false,
                    data: None,
                }),
                Err(error) => Err(format!(
                    "Could not read value \"{value_name}\" in {full}: {}",
                    io_reason(&error, hive)
                )),
            },
        }
    }

    fn write_value(
        hive: RegHive,
        key_path: &str,
        value_name: &str,
        data: &RegData,
    ) -> Result<(), String> {
        let full = full_reg_path(hive, key_path);
        let root = root_key(hive);
        let (key, _) = root.create_subkey(key_path).map_err(|error| {
            format!(
                "Could not open or create {full}: {}",
                io_reason(&error, hive)
            )
        })?;
        key.set_raw_value(value_name, &data_to_raw(data))
            .map_err(|error| {
                format!(
                    "Could not write value \"{value_name}\" in {full}: {}",
                    io_reason(&error, hive)
                )
            })
    }

    fn delete_value(hive: RegHive, key_path: &str, value_name: &str) -> Result<(), String> {
        let full = full_reg_path(hive, key_path);
        match root_key(hive).open_subkey_with_flags(key_path, KEY_SET_VALUE) {
            Err(error) if is_not_found(&error) => Ok(()),
            Err(error) => Err(format!(
                "Could not open {full} to remove a value: {}",
                io_reason(&error, hive)
            )),
            Ok(key) => match key.delete_value(value_name) {
                Ok(()) => Ok(()),
                Err(error) if is_not_found(&error) => Ok(()),
                Err(error) => Err(format!(
                    "Could not remove value \"{value_name}\" in {full}: {}",
                    io_reason(&error, hive)
                )),
            },
        }
    }

    fn delete_empty_key(hive: RegHive, key_path: &str) {
        let _ = root_key(hive).delete_subkey(key_path);
    }

    fn delete_tree(hive: RegHive, key_path: &str) -> Result<(), String> {
        let full = full_reg_path(hive, key_path);
        match root_key(hive).delete_subkey_all(key_path) {
            Ok(()) => Ok(()),
            Err(error) if is_not_found(&error) => Ok(()),
            Err(error) => Err(format!(
                "Could not remove {full}: {}",
                io_reason(&error, hive)
            )),
        }
    }

    fn restore_snapshot(snapshot: &RegistrySnapshot) -> Result<(), String> {
        if snapshot.existed {
            let data = snapshot
                .data
                .as_ref()
                .ok_or_else(|| "The backup value has no saved data.".to_string())?;
            write_value(snapshot.hive, &snapshot.key_path, &snapshot.value_name, data)
        } else {
            delete_value(snapshot.hive, &snapshot.key_path, &snapshot.value_name)?;
            if !snapshot.key_existed {
                delete_empty_key(snapshot.hive, &snapshot.key_path);
            }
            Ok(())
        }
    }

    fn restore_all(snapshots: &[RegistrySnapshot]) -> Result<(), String> {
        let mut errors = Vec::new();
        for snapshot in snapshots {
            if let Err(error) = restore_snapshot(snapshot) {
                errors.push(error);
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join(" "))
        }
    }

    #[derive(Debug)]
    struct CmdOutput {
        success: bool,
        code: Option<i32>,
        stdout: String,
        stderr: String,
    }

    impl CmdOutput {
        fn summary(&self) -> String {
            let text = if !self.stderr.trim().is_empty() {
                self.stderr.trim()
            } else {
                self.stdout.trim()
            };
            let compact = text.split_whitespace().collect::<Vec<_>>().join(" ");
            if compact.is_empty() {
                format!(
                    "The tool exited with code {}.",
                    self.code
                        .map(|code| code.to_string())
                        .unwrap_or_else(|| "unknown".to_string())
                )
            } else {
                compact.chars().take(600).collect()
            }
        }

        fn failure(&self, context: &str) -> String {
            let summary = self.summary();
            if summary.is_empty() {
                context.to_string()
            } else {
                format!("{context}: {summary}")
            }
        }
    }

    fn tool_path(name: &str) -> PathBuf {
        let candidate = crate::winutil::system32_dir().join(name);
        if candidate.is_file() {
            candidate
        } else {
            PathBuf::from(name)
        }
    }

    fn powershell_path() -> PathBuf {
        let candidate = crate::winutil::system32_dir()
            .join("WindowsPowerShell")
            .join("v1.0")
            .join("powershell.exe");
        if candidate.is_file() {
            candidate
        } else {
            PathBuf::from("powershell.exe")
        }
    }

    fn join_reader(handle: Option<thread::JoinHandle<Vec<u8>>>) -> Vec<u8> {
        handle
            .and_then(|handle| handle.join().ok())
            .unwrap_or_default()
    }

    fn run_process(
        program: &Path,
        args: &[&OsStr],
        timeout: Duration,
    ) -> Result<CmdOutput, String> {
        use std::os::windows::process::CommandExt;
        let mut child = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|error| format!("Could not start {}: {error}", program.display()))?;
        let stdout_handle = child.stdout.take().map(|mut pipe| {
            thread::spawn(move || {
                let mut bytes = Vec::new();
                let _ = pipe.read_to_end(&mut bytes);
                bytes
            })
        });
        let stderr_handle = child.stderr.take().map(|mut pipe| {
            thread::spawn(move || {
                let mut bytes = Vec::new();
                let _ = pipe.read_to_end(&mut bytes);
                bytes
            })
        });
        let started = Instant::now();
        let status;
        loop {
            match child.try_wait() {
                Ok(Some(exit)) => {
                    status = exit;
                    break;
                }
                Ok(None) => {
                    if started.elapsed() >= timeout {
                        let _ = child.kill();
                        let _ = child.wait();
                        let _ = join_reader(stdout_handle);
                        let _ = join_reader(stderr_handle);
                        return Err(format!(
                            "{} did not finish within {} seconds.",
                            program.display(),
                            timeout.as_secs()
                        ));
                    }
                    thread::sleep(Duration::from_millis(25));
                }
                Err(error) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = join_reader(stdout_handle);
                    let _ = join_reader(stderr_handle);
                    return Err(format!("Could not wait for {}: {error}", program.display()));
                }
            }
        }
        let stdout_bytes = join_reader(stdout_handle);
        let stderr_bytes = join_reader(stderr_handle);
        let stdout = String::from_utf8_lossy(&stdout_bytes)
            .trim_start_matches('\u{feff}')
            .to_string();
        let stderr = String::from_utf8_lossy(&stderr_bytes)
            .trim_start_matches('\u{feff}')
            .to_string();
        Ok(CmdOutput {
            success: status.success(),
            code: status.code(),
            stdout,
            stderr,
        })
    }

    fn run_tool(name: &str, args: &[&str], timeout: Duration) -> Result<CmdOutput, String> {
        let os_args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
        run_process(&tool_path(name), &os_args, timeout)
    }

    fn run_powershell(script: &str, timeout: Duration) -> Result<CmdOutput, String> {
        let args = [
            OsStr::new("-NoProfile"),
            OsStr::new("-NonInteractive"),
            OsStr::new("-ExecutionPolicy"),
            OsStr::new("Bypass"),
            OsStr::new("-Command"),
            OsStr::new(script),
        ];
        run_process(&powershell_path(), &args, timeout)
    }

    // --- Backups ---

    fn write_registry_backup(
        id: &str,
        name: &str,
        plans: &[RegPlan],
        now: u64,
    ) -> Result<(PathBuf, BackupDocument), String> {
        let dir = backup_dir().ok_or_else(|| "Could not find %APPDATA% for backups.".to_string())?;
        fs::create_dir_all(&dir)
            .map_err(|error| format!("Could not create the backups folder: {error}"))?;
        let base = unique_backup_base(&dir, id, now);
        let mut values = Vec::with_capacity(plans.len());
        for plan in plans {
            values.push(read_snapshot(plan.hive, plan.key, plan.value)?);
        }
        let mut branches = Vec::new();
        let mut exported_paths = Vec::new();
        for (index, (hive, key_path)) in registry_branches(id, plans).into_iter().enumerate() {
            let existed = branch_exists(hive, key_path);
            let mut reg_file = None;
            let mut reg_error = None;
            if existed {
                let file_name = format!("{base}-branch{index}.reg");
                let target = dir.join(&file_name);
                let full = full_reg_path(hive, key_path);
                let args = [
                    OsStr::new("export"),
                    OsStr::new(&full),
                    target.as_os_str(),
                    OsStr::new("/y"),
                ];
                match run_process(&tool_path("reg.exe"), &args, CMD_TIMEOUT) {
                    Ok(output) if output.success => {
                        reg_file = Some(file_name);
                        exported_paths.push(target);
                    }
                    Ok(output) => reg_error = Some(output.failure("reg.exe export failed")),
                    Err(error) => reg_error = Some(error),
                }
            }
            branches.push(BranchSnapshot {
                hive,
                key_path: key_path.to_string(),
                existed,
                reg_file,
                reg_error,
            });
        }
        let doc = BackupDocument {
            tweak_id: id.to_string(),
            tweak_name: name.to_string(),
            exported_at_unix: now,
            exported_at: crate::util::display_timestamp_for_secs(now),
            payload: BackupPayload::Registry { branches, values },
        };
        match write_backup_document(&dir, &base, &doc) {
            Ok(path) => Ok((path, doc)),
            Err(error) => {
                for path in exported_paths {
                    let _ = fs::remove_file(path);
                }
                Err(error)
            }
        }
    }

    fn write_power_backup(
        id: &str,
        name: &str,
        snapshot: &PowerSnapshot,
        now: u64,
    ) -> Result<(PathBuf, BackupDocument), String> {
        let dir = backup_dir().ok_or_else(|| "Could not find %APPDATA% for backups.".to_string())?;
        fs::create_dir_all(&dir)
            .map_err(|error| format!("Could not create the backups folder: {error}"))?;
        let base = unique_backup_base(&dir, id, now);
        let doc = BackupDocument {
            tweak_id: id.to_string(),
            tweak_name: name.to_string(),
            exported_at_unix: now,
            exported_at: crate::util::display_timestamp_for_secs(now),
            payload: BackupPayload::Power {
                aspm: snapshot.clone(),
            },
        };
        let path = write_backup_document(&dir, &base, &doc)?;
        Ok((path, doc))
    }

    // --- powercfg helpers ---

    fn active_scheme_guid() -> Result<String, String> {
        let output = run_tool("powercfg.exe", &["/getactivescheme"], CMD_TIMEOUT)?;
        if !output.success {
            return Err(output.failure("Could not read the active power plan"));
        }
        parse_active_scheme(&output.stdout)
            .ok_or_else(|| "Windows did not report an active power plan.".to_string())
    }

    fn query_aspm(scheme_guid: &str) -> Result<AspmState, String> {
        let output = run_tool(
            "powercfg.exe",
            &["/query", scheme_guid, "SUB_PCIEXPRESS"],
            CMD_TIMEOUT,
        )?;
        if !output.success {
            return Err(output.failure("Could not read the PCIe link power setting"));
        }
        Ok(parse_aspm_query(&output.stdout))
    }

    fn set_aspm_value(scheme_guid: &str, ac: bool, value: u32) -> Result<(), String> {
        let switch = if ac { "/setacvalueindex" } else { "/setdcvalueindex" };
        let value_text = value.to_string();
        let output = run_tool(
            "powercfg.exe",
            &[switch, scheme_guid, "SUB_PCIEXPRESS", "ASPM", &value_text],
            CMD_TIMEOUT,
        )?;
        if output.success {
            Ok(())
        } else {
            Err(output.failure("Could not change the PCIe link power setting"))
        }
    }

    fn activate_plan(scheme_guid: &str) -> Result<(), String> {
        let output = run_tool("powercfg.exe", &["/setactive", scheme_guid], CMD_TIMEOUT)?;
        if output.success {
            Ok(())
        } else {
            Err(output.failure("Could not reapply the power plan"))
        }
    }

    fn add_restart_hints(message: &mut String, badges: TweakBadges) {
        if badges.reboot {
            message.push_str(" Restart Windows to finish.");
        }
        if badges.explorer_restart {
            message.push_str(" Restart Explorer to finish the change.");
        }
    }

    // --- Apply / revert ---

    pub fn apply_tweak_windows(id: &str) -> Result<TweakOutcome, String> {
        let def = definition(id).ok_or_else(|| format!("Unknown tweak: {id}"))?;
        if needs_admin(id) && !crate::winutil::is_elevated() {
            return Err(format!(
                "Administrator rights are required to change {}. Run Ferrite as administrator and try again.",
                def.name
            ));
        }
        if id == "gaming-pcie-aspm" {
            return apply_pcie_aspm(def);
        }
        let plans =
            registry_plans(id).ok_or_else(|| format!("Unknown tweak: {id}"))?;
        let now = crate::util::now_unix_secs();
        let (backup_path, doc) = write_registry_backup(id, def.name, &plans, now)?;
        let snapshots = match &doc.payload {
            BackupPayload::Registry { values, .. } => values.clone(),
            BackupPayload::Power { .. } => {
                return Err("The backup file does not contain registry data.".to_string())
            }
        };
        for plan in &plans {
            if let Err(error) = write_value(plan.hive, plan.key, plan.value, &plan.desired) {
                let mut message = format!("Could not apply {}: {error}", def.name);
                match restore_all(&snapshots) {
                    Ok(()) => message.push_str(" The original values were restored."),
                    Err(rollback_error) => message.push_str(&format!(
                        " Automatic rollback also failed ({rollback_error}); use Revert to restore the backup."
                    )),
                }
                return Err(message);
            }
        }
        let backup_name = backup_path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
        let mut message = format!("Applied {}.", def.name);
        add_restart_hints(&mut message, def.badges);
        let log_line = format!(
            "Applied | {} ({}) | backup={}",
            def.name,
            id,
            backup_name.as_deref().unwrap_or("none")
        );
        if let Some(warning) = log_best_effort(&log_line) {
            message.push(' ');
            message.push_str(&warning);
        }
        Ok(TweakOutcome {
            message,
            needs_reboot: def.badges.reboot,
            needs_explorer_restart: def.badges.explorer_restart,
            backup_path: Some(backup_path),
        })
    }

    fn apply_pcie_aspm(def: &TweakDefinition) -> Result<TweakOutcome, String> {
        let scheme_guid = active_scheme_guid()?;
        let state = query_aspm(&scheme_guid)?;
        let Some(ac) = state.ac else {
            return Err(
                "Could not read the current PCIe Link State Power Management value. Nothing was changed."
                    .to_string(),
            );
        };
        if ac == 0 {
            return Err(
                "PCIe Link State Power Management is already off on the active power plan. Nothing was changed."
                    .to_string(),
            );
        }
        let snapshot = PowerSnapshot {
            scheme_guid: scheme_guid.clone(),
            ac: Some(ac),
            dc: state.dc,
        };
        let now = crate::util::now_unix_secs();
        let (backup_path, _doc) = write_power_backup(def.id, def.name, &snapshot, now)?;
        if let Err(error) = set_aspm_value(&scheme_guid, true, 0) {
            return Err(format!(
                "Could not change PCIe Link State Power Management: {error}. The backup was kept; use Revert if the setting changed."
            ));
        }
        if let Err(error) = activate_plan(&scheme_guid) {
            return Err(format!(
                "The PCIe setting was changed, but Windows could not reapply the power plan: {error}. Use Revert to restore the backup."
            ));
        }
        let backup_name = backup_path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
        let mut message = format!(
            "Applied {}. PCI Express link power saving is off on the active plan; idle power use can rise slightly.",
            def.name
        );
        let log_line = format!(
            "Applied | {} ({}) | backup={}",
            def.name,
            def.id,
            backup_name.as_deref().unwrap_or("none")
        );
        if let Some(warning) = log_best_effort(&log_line) {
            message.push(' ');
            message.push_str(&warning);
        }
        Ok(TweakOutcome {
            message,
            needs_reboot: def.badges.reboot,
            needs_explorer_restart: def.badges.explorer_restart,
            backup_path: Some(backup_path),
        })
    }

    pub fn revert_tweak_windows(id: &str) -> Result<TweakOutcome, String> {
        let def = definition(id).ok_or_else(|| format!("Unknown tweak: {id}"))?;
        if needs_admin(id) && !crate::winutil::is_elevated() {
            return Err(format!(
                "Administrator rights are required to revert {}. Run Ferrite as administrator and try again.",
                def.name
            ));
        }
        if id == "gaming-pcie-aspm" {
            return revert_pcie_aspm(def);
        }
        let backup_path = latest_backup_path(id).ok_or_else(|| {
            format!(
                "No Ferrite backup was found for {}. Nothing was reverted.",
                def.name
            )
        })?;
        let doc = load_backup_document(&backup_path)?;
        if doc.tweak_id != id {
            return Err("The backup file belongs to a different tweak. Nothing was reverted.".to_string());
        }
        let (branches, snapshots) = match &doc.payload {
            BackupPayload::Registry { branches, values } => (branches, values),
            BackupPayload::Power { .. } => {
                return Err("The backup file does not contain registry data.".to_string())
            }
        };
        let mut errors = Vec::new();
        for snapshot in snapshots {
            if let Err(error) = restore_snapshot(snapshot) {
                errors.push(error);
            }
        }
        if let Some(primary) = branches.first() {
            if !primary.existed {
                if let Err(error) = delete_tree(primary.hive, &primary.key_path) {
                    errors.push(error);
                }
            }
        }
        if !errors.is_empty() {
            return Err(format!(
                "Could not fully revert {}: {}. The backup was kept so you can try again.",
                def.name,
                errors.join(" ")
            ));
        }
        let backup_name = backup_path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
        let mut message = format!("Reverted {} to its previous state.", def.name);
        add_restart_hints(&mut message, def.badges);
        if let Err(error) = consume_backup(&backup_path) {
            message.push_str(&format!(" {error}"));
        }
        let log_line = format!(
            "Reverted | {} ({}) | backup={}",
            def.name,
            id,
            backup_name.as_deref().unwrap_or("none")
        );
        if let Some(warning) = log_best_effort(&log_line) {
            message.push(' ');
            message.push_str(&warning);
        }
        Ok(TweakOutcome {
            message,
            needs_reboot: def.badges.reboot,
            needs_explorer_restart: def.badges.explorer_restart,
            backup_path: Some(backup_path),
        })
    }

    fn revert_pcie_aspm(def: &TweakDefinition) -> Result<TweakOutcome, String> {
        let backup_path = latest_backup_path(def.id).ok_or_else(|| {
            format!(
                "No Ferrite backup was found for {}. Nothing was reverted.",
                def.name
            )
        })?;
        let doc = load_backup_document(&backup_path)?;
        if doc.tweak_id != def.id {
            return Err("The backup file belongs to a different tweak. Nothing was reverted.".to_string());
        }
        let snapshot = match &doc.payload {
            BackupPayload::Power { aspm } => aspm.clone(),
            BackupPayload::Registry { .. } => {
                return Err("The backup file does not contain power setting data.".to_string())
            }
        };
        let scheme_guid = normalize_guid(&snapshot.scheme_guid).ok_or_else(|| {
            "The backup file has an invalid power plan identifier. Nothing was reverted.".to_string()
        })?;
        let ac = snapshot.ac.ok_or_else(|| {
            "The backup file does not contain the original AC power setting.".to_string()
        })?;
        set_aspm_value(&scheme_guid, true, ac)?;
        if let Some(dc) = snapshot.dc {
            set_aspm_value(&scheme_guid, false, dc)?;
        }
        if let Ok(active) = active_scheme_guid() {
            if active == scheme_guid {
                if let Err(error) = activate_plan(&scheme_guid) {
                    return Err(format!(
                        "The original PCIe values were written, but Windows could not reapply the power plan: {error}. The backup was kept; try Revert again."
                    ));
                }
            }
        }
        let backup_name = backup_path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
        let mut message = format!("Reverted {} to its previous power setting.", def.name);
        if let Err(error) = consume_backup(&backup_path) {
            message.push_str(&format!(" {error}"));
        }
        let log_line = format!(
            "Reverted | {} ({}) | backup={}",
            def.name,
            def.id,
            backup_name.as_deref().unwrap_or("none")
        );
        if let Some(warning) = log_best_effort(&log_line) {
            message.push(' ');
            message.push_str(&warning);
        }
        Ok(TweakOutcome {
            message,
            needs_reboot: def.badges.reboot,
            needs_explorer_restart: def.badges.explorer_restart,
            backup_path: Some(backup_path),
        })
    }

    fn read_actual_state(def: &TweakDefinition) -> Result<(bool, String), String> {
        if def.id == "gaming-pcie-aspm" {
            let scheme_guid = active_scheme_guid()?;
            let state = query_aspm(&scheme_guid)?;
            let ac = state
                .ac
                .ok_or_else(|| "Windows did not report an AC PCIe link power value.".to_string())?;
            let detail = match ac {
                0 => "Off (low latency)".to_string(),
                1 => "On (moderate power saving)".to_string(),
                2 => "On (maximum power saving)".to_string(),
                other => format!("On (AC value {other})"),
            };
            return Ok((ac == 0, detail));
        }
        let plans =
            registry_plans(&def.id).ok_or_else(|| "Unknown tweak.".to_string())?;
        let mut snapshots = Vec::with_capacity(plans.len());
        for plan in &plans {
            snapshots.push(read_snapshot(plan.hive, plan.key, plan.value)?);
        }
        if def.id == "gaming-game-mode" {
            let first = &snapshots[0];
            return Ok(match (&first.existed, first.data.as_ref()) {
                (false, _) => (true, "On (Windows default)".to_string()),
                (true, Some(RegData::Dword(1))) => (true, "On".to_string()),
                (true, Some(RegData::Dword(0))) => (false, "Off".to_string()),
                (true, Some(other)) => {
                    (false, format!("Custom value ({})", describe_reg_data(other)))
                }
                (true, None) => (false, "Missing value".to_string()),
            });
        }
        if def.id == "enthusiast-classic-context-menu" {
            let snapshot = &snapshots[0];
            let enabled = snapshot.key_existed
                && (!snapshot.existed
                    || matches!(snapshot.data, Some(RegData::Sz(ref text)) if text.is_empty()));
            return Ok((
                enabled,
                if enabled {
                    "Enabled".to_string()
                } else {
                    "Disabled".to_string()
                },
            ));
        }
        let matched = plans
            .iter()
            .zip(&snapshots)
            .filter(|(plan, snapshot)| {
                snapshot.existed && snapshot.data.as_ref() == Some(&plan.desired)
            })
            .count();
        let total = plans.len();
        let applied = matched == total;
        let detail = match def.id {
            "gaming-hags" => match (&snapshots[0].existed, snapshots[0].data.as_ref()) {
                (false, _) => "Off (default)".to_string(),
                (true, Some(RegData::Dword(2))) => "On".to_string(),
                (true, Some(RegData::Dword(1))) => "Off".to_string(),
                (true, Some(other)) => {
                    format!("Custom value ({})", describe_reg_data(other))
                }
                (true, None) => "Off".to_string(),
            },
            "gaming-disable-game-dvr" => {
                if applied {
                    "Background capture off".to_string()
                } else {
                    "Background capture allowed".to_string()
                }
            }
            _ => {
                if applied {
                    "Active".to_string()
                } else {
                    format!("Not active ({matched} of {total} settings match)")
                }
            }
        };
        Ok((applied, detail))
    }

    pub fn read_states_windows() -> Vec<TweakState> {
        definitions()
            .iter()
            .map(|def| {
                let can_revert = latest_backup_path(def.id).is_some();
                let (applied, detail) = match read_actual_state(def) {
                    Ok((applied, detail)) => (applied, detail),
                    Err(error) => (false, format!("Could not read current state: {error}")),
                };
                TweakState {
                    id: def.id.to_string(),
                    applied,
                    can_revert,
                    detail,
                }
            })
            .collect()
    }

    // --- Restore points ---

    fn read_dword_optional(key_path: &str, value_name: &str) -> Option<u32> {
        let key = RegKey::predef(HKEY_LOCAL_MACHINE)
            .open_subkey_with_flags(key_path, KEY_READ)
            .ok()?;
        key.get_value::<u32, _>(value_name).ok()
    }

    fn protection_from_registry() -> Option<bool> {
        let policy_disable_sr = read_dword_optional(
            "SOFTWARE\\Policies\\Microsoft\\Windows NT\\SystemRestore",
            "DisableSR",
        );
        let current_disable_sr = read_dword_optional(
            "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\SystemRestore",
            "DisableSR",
        );
        let rp_session_interval = read_dword_optional(
            "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\SystemRestore",
            "RPSessionInterval",
        );
        evaluate_protection(policy_disable_sr, current_disable_sr, rp_session_interval)
    }

    pub fn system_protection_status_windows() -> ProtectionStatus {
        let enabled = protection_from_registry();
        let detail = match enabled {
            Some(true) => {
                "System Protection is on. Create Restore Point can make a checkpoint before tweaks."
                    .to_string()
            }
            Some(false) => {
                "System Protection is off. Turn it on from the System Restore page before creating a restore point."
                    .to_string()
            }
            None => {
                "Ferrite could not confirm whether System Protection is on. Windows may still allow a restore point."
                    .to_string()
            }
        };
        ProtectionStatus { enabled, detail }
    }

    pub fn create_restore_point_windows() -> Result<String, String> {
        if !crate::winutil::is_elevated() {
            return Err(
                "Administrator rights are required to create a restore point. Run Ferrite as administrator and try again."
                    .to_string(),
            );
        }
        let script = concat!(
            "$ErrorActionPreference = 'Stop'\n",
            "try {\n",
            "  Checkpoint-Computer -Description \"Ferrite Pre-Tweak\" -RestorePointType \"MODIFY_SETTINGS\" -ErrorAction Stop\n",
            "  Write-Output 'FERRITE_RESTORE_POINT_OK'\n",
            "} catch {\n",
            "  [Console]::Error.WriteLine($_.Exception.Message)\n",
            "  exit 1\n",
            "}\n"
        );
        let output = run_powershell(script, RESTORE_POINT_TIMEOUT)?;
        if !output.success {
            let summary = output.summary();
            let hint = if summary.to_ascii_lowercase().contains("24 hours")
                || summary.to_ascii_lowercase().contains("frequency")
            {
                " Windows allows one restore point every 24 hours by default."
            } else {
                ""
            };
            return Err(format!(
                "Windows could not create the restore point: {summary}.{hint}"
            ));
        }
        if !output.stdout.contains("FERRITE_RESTORE_POINT_OK") {
            return Err(format!(
                "Windows did not confirm that the restore point was created. {}",
                output.summary()
            ));
        }
        let mut message = format!("Restore point \"{RESTORE_POINT_DESCRIPTION}\" created.");
        let log_line = format!("Restore point created | {RESTORE_POINT_DESCRIPTION}");
        if let Some(warning) = log_best_effort(&log_line) {
            message.push(' ');
            message.push_str(&warning);
        }
        Ok(message)
    }

    // --- Explorer restart ---

    pub fn restart_explorer_windows() -> Result<(), String> {
        let script = concat!(
            "$ErrorActionPreference = 'Stop'\n",
            "try {\n",
            "  Stop-Process -Name explorer -Force -ErrorAction SilentlyContinue\n",
            "  Start-Sleep -Milliseconds 800\n",
            "  if (-not (Get-Process -Name explorer -ErrorAction SilentlyContinue)) { Start-Process explorer.exe }\n",
            "  Write-Output 'FERRITE_EXPLORER_RESTARTED'\n",
            "} catch {\n",
            "  [Console]::Error.WriteLine($_.Exception.Message)\n",
            "  exit 1\n",
            "}\n"
        );
        let output = run_powershell(script, RESTART_EXPLORER_TIMEOUT)?;
        if !output.success {
            return Err(output.failure("Could not restart Explorer"));
        }
        Ok(())
    }

    // --- Power plans ---

    pub fn list_power_plans_windows() -> Result<Vec<PowerPlan>, String> {
        let output = run_tool("powercfg.exe", &["/list"], CMD_TIMEOUT)?;
        if !output.success {
            return Err(output.failure("Could not list power plans"));
        }
        Ok(parse_powercfg_list(&output.stdout))
    }

    pub fn set_power_plan_windows(guid: &str) -> Result<String, String> {
        let guid = normalize_guid(guid)
            .ok_or_else(|| "The power plan identifier is not valid.".to_string())?;
        let output = run_tool("powercfg.exe", &["/setactive", &guid], CMD_TIMEOUT)?;
        if !output.success {
            return Err(output.failure("Could not switch the power plan"));
        }
        let name = list_power_plans_windows()
            .ok()
            .and_then(|plans| plans.into_iter().find(|plan| plan.guid == guid))
            .map(|plan| plan.name);
        let label = name.unwrap_or_else(|| guid.clone());
        let mut message = format!("Active power plan changed to {label}.");
        let log_line = format!("Applied | Power plan | {label} ({guid})");
        if let Some(warning) = log_best_effort(&log_line) {
            message.push(' ');
            message.push_str(&warning);
        }
        Ok(message)
    }

    pub fn unlock_ultimate_performance_windows() -> Result<String, String> {
        if !crate::winutil::is_elevated() {
            return Err(
                "Administrator rights are required to unlock Ultimate Performance. Run Ferrite as administrator and try again."
                    .to_string(),
            );
        }
        let output = run_tool(
            "powercfg.exe",
            &["-duplicatescheme", ULTIMATE_PERFORMANCE_GUID],
            CMD_TIMEOUT,
        )?;
        let combined = format!("{} {}", output.stdout, output.stderr).to_ascii_lowercase();
        if !output.success || combined.contains("unable to perform") {
            return Err(output.failure("Could not unlock Ultimate Performance"));
        }
        let mut message =
            "Ultimate Performance is unlocked. Select it in the power plan list below.".to_string();
        let log_line = format!(
            "Applied | Unlock Ultimate Performance | {ULTIMATE_PERFORMANCE_GUID}"
        );
        if let Some(warning) = log_best_effort(&log_line) {
            message.push(' ');
            message.push_str(&warning);
        }
        Ok(message)
    }

    // --- Machine type ---

    pub fn is_laptop_or_battery_windows() -> bool {
        let Some(_com) = crate::wmiutil::init_com() else {
            return false;
        };
        let Some(services) = crate::wmiutil::connect_wmi("ROOT\\CIMV2") else {
            return false;
        };
        if let Ok(objects) = crate::wmiutil::query_objects(
            &services,
            "SELECT PCSystemType FROM Win32_ComputerSystem",
            2,
            crate::wmiutil::QUERY_TIMEOUT,
        ) {
            for object in &objects {
                if crate::wmiutil::u32_value(object, "PCSystemType") == Some(2) {
                    return true;
                }
            }
        }
        crate::wmiutil::query_objects(
            &services,
            "SELECT Name FROM Win32_Battery",
            1,
            crate::wmiutil::QUERY_TIMEOUT,
        )
        .map(|batteries| !batteries.is_empty())
        .unwrap_or(false)
    }
}

// --- Public entry points ---

/// Read the actual Windows state for every tweak, in definition order.
pub fn read_states() -> Vec<TweakState> {
    #[cfg(windows)]
    {
        windows_impl::read_states_windows()
    }
    #[cfg(not(windows))]
    {
        definitions()
            .iter()
            .map(|def| TweakState {
                id: def.id.to_string(),
                applied: false,
                can_revert: false,
                detail: "Tweaks are only available on Windows.".to_string(),
            })
            .collect()
    }
}

/// Apply one tweak. A backup is written before any change is made.
pub fn apply_tweak(id: &str) -> Result<TweakOutcome, String> {
    #[cfg(windows)]
    {
        windows_impl::apply_tweak_windows(id)
    }
    #[cfg(not(windows))]
    {
        let _ = id;
        Err("Tweaks are only available on Windows.".to_string())
    }
}

/// Revert one tweak from its latest Ferrite backup.
pub fn revert_tweak(id: &str) -> Result<TweakOutcome, String> {
    #[cfg(windows)]
    {
        windows_impl::revert_tweak_windows(id)
    }
    #[cfg(not(windows))]
    {
        let _ = id;
        Err("Tweaks are only available on Windows.".to_string())
    }
}

/// Check whether Windows System Protection appears to be enabled.
pub fn system_protection_status() -> ProtectionStatus {
    #[cfg(windows)]
    {
        windows_impl::system_protection_status_windows()
    }
    #[cfg(not(windows))]
    {
        ProtectionStatus {
            enabled: None,
            detail: "System Protection is only available on Windows.".to_string(),
        }
    }
}

/// Create a System Restore point with the exact `Checkpoint-Computer` request.
pub fn create_restore_point() -> Result<String, String> {
    #[cfg(windows)]
    {
        windows_impl::create_restore_point_windows()
    }
    #[cfg(not(windows))]
    {
        Err("System Restore is only available on Windows.".to_string())
    }
}

/// True when the PC looks like a laptop or has a battery.
pub fn is_laptop_or_battery() -> bool {
    #[cfg(windows)]
    {
        windows_impl::is_laptop_or_battery_windows()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Restart Windows Explorer after a confirmation from the caller.
pub fn restart_explorer() -> Result<(), String> {
    #[cfg(windows)]
    {
        windows_impl::restart_explorer_windows()
    }
    #[cfg(not(windows))]
    {
        Err("Restarting Explorer is only available on Windows.".to_string())
    }
}

/// Read the Windows power plans from `powercfg /list`.
pub fn list_power_plans() -> Result<Vec<PowerPlan>, String> {
    #[cfg(windows)]
    {
        windows_impl::list_power_plans_windows()
    }
    #[cfg(not(windows))]
    {
        Err("Power plans are only available on Windows.".to_string())
    }
}

/// Make a validated power plan active.
pub fn set_power_plan(guid: &str) -> Result<String, String> {
    #[cfg(windows)]
    {
        windows_impl::set_power_plan_windows(guid)
    }
    #[cfg(not(windows))]
    {
        let _ = guid;
        Err("Power plans are only available on Windows.".to_string())
    }
}

/// Unlock the hidden Ultimate Performance power plan.
pub fn unlock_ultimate_performance() -> Result<String, String> {
    #[cfg(windows)]
    {
        windows_impl::unlock_ultimate_performance_windows()
    }
    #[cfg(not(windows))]
    {
        Err("Power plans are only available on Windows.".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_test_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "ferrite-tweaks-test-{}-{}-{}",
            tag,
            std::process::id(),
            nanos
        ));
        fs::create_dir_all(&dir).expect("create temp test dir");
        dir
    }

    #[test]
    fn definitions_cover_all_requested_tweaks() {
        let ids: Vec<&str> = definitions().iter().map(|def| def.id).collect();
        assert_eq!(ids.len(), 9);
        for expected in [
            "gaming-game-mode",
            "gaming-disable-game-dvr",
            "gaming-hags",
            "gaming-pcie-aspm",
            "slow-telemetry-ad-id",
            "slow-widgets-tips",
            "slow-copilot-recall",
            "slow-visual-effects",
            "enthusiast-classic-context-menu",
        ] {
            assert!(ids.contains(&expected), "missing {expected}");
        }
        let mut unique = ids.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), ids.len());
        assert_eq!(TweakGroup::SlowPrivacy.label(), "Slow PCs & Privacy");
    }

    #[test]
    fn every_registry_tweak_has_backup_plans_and_never_targets_services() {
        for def in definitions() {
            if def.id == "gaming-pcie-aspm" {
                assert!(def.badges.desktop_only);
                continue;
            }
            let plans = registry_plans(def.id).unwrap_or_else(|| panic!("no plans for {}", def.id));
            assert!(!plans.is_empty());
            for plan in &plans {
                let full = format!("{}\\{}", plan.hive.label(), plan.key).to_ascii_lowercase();
                for forbidden in ["windows defender", "windowsupdate", "windows update", "microsoft store", "windowsstore"] {
                    assert!(!full.contains(forbidden), "{} touches {full}", def.id);
                }
                assert!(!plan.key.is_empty());
            }
        }
    }

    #[test]
    fn badge_and_admin_rules_match_policies() {
        assert!(needs_admin("gaming-hags"));
        assert!(needs_admin("gaming-pcie-aspm"));
        assert!(needs_admin("slow-telemetry-ad-id"));
        assert!(needs_admin("slow-copilot-recall"));
        assert!(!needs_admin("gaming-game-mode"));
        assert!(!needs_admin("enthusiast-classic-context-menu"));
        let classic = definition("enthusiast-classic-context-menu").unwrap();
        assert!(classic.badges.explorer_restart);
        assert_eq!(
            registry_branches(classic.id, &registry_plans(classic.id).unwrap())[0].1,
            CLASSIC_CONTEXT_PARENT
        );
    }

    #[test]
    fn reg_data_round_trips_all_supported_types() {
        let samples = [
            RegData::Sz("hello world".to_string()),
            RegData::Sz(String::new()),
            RegData::ExpandSz("%USERPROFILE%\\Games".to_string()),
            RegData::Dword(0),
            RegData::Dword(u32::MAX),
            RegData::Qword(0),
            RegData::Qword(u64::MAX),
            RegData::Binary(Vec::new()),
            RegData::Binary(vec![0, 1, 2, 254, 255]),
            RegData::MultiSz(Vec::new()),
            RegData::MultiSz(vec!["one".to_string(), "two".to_string()]),
            RegData::MultiSz(vec!["single".to_string()]),
        ];
        for sample in samples {
            let encoded = encode_reg_data(&sample);
            let decoded = decode_reg_data(sample.type_name(), &encoded)
                .unwrap_or_else(|error| panic!("decode failed for {sample:?}: {error}"));
            assert_eq!(decoded, sample);
        }
    }

    #[test]
    fn reg_data_json_round_trips() {
        let samples = [
            RegData::Sz("C:\\Games".to_string()),
            RegData::ExpandSz("%LOCALAPPDATA%\\Test".to_string()),
            RegData::Dword(42),
            RegData::Qword(9_000_000_000),
            RegData::Binary(vec![0xde, 0xad, 0xbe, 0xef]),
            RegData::MultiSz(vec!["alpha".to_string(), "beta".to_string()]),
        ];
        for sample in samples {
            let (type_name, value) = reg_data_to_json(&sample);
            let parsed = reg_data_from_json(type_name, &value).unwrap();
            assert_eq!(parsed, sample);
        }
        assert!(reg_data_from_json("REG_DWORD", &json!(-1)).is_err());
        assert!(reg_data_from_json("REG_DWORD", &json!(5_000_000_000u64)).is_err());
        assert!(reg_data_from_json("REG_BINARY", &json!("abc")).is_err());
        assert!(reg_data_from_json("REG_SZ", &json!(5)).is_err());
        assert!(reg_data_from_json("REG_UNKNOWN", &json!("x")).is_err());
    }

    #[test]
    fn hex_helpers_validate_input() {
        assert_eq!(encode_hex(&[0, 15, 255]), "000fff");
        assert_eq!(decode_hex("000fff").unwrap(), vec![0, 15, 255]);
        assert!(decode_hex("0").is_err());
        assert!(decode_hex("zz").is_err());
        assert!(decode_hex("é0").is_err());
    }

    fn sample_registry_doc() -> BackupDocument {
        BackupDocument {
            tweak_id: "sample-tweak".to_string(),
            tweak_name: "Sample Tweak".to_string(),
            exported_at_unix: 1_797_780_645,
            exported_at: crate::util::display_timestamp_for_secs(1_797_780_645),
            payload: BackupPayload::Registry {
                branches: vec![
                    BranchSnapshot {
                        hive: RegHive::Hkcu,
                        key_path: "Software\\Sample".to_string(),
                        existed: true,
                        reg_file: Some("tweak-sample-tweak-1797780645-branch0.reg".to_string()),
                        reg_error: None,
                    },
                    BranchSnapshot {
                        hive: RegHive::Hklm,
                        key_path: "SOFTWARE\\Sample".to_string(),
                        existed: false,
                        reg_file: None,
                        reg_error: Some("not found".to_string()),
                    },
                ],
                values: vec![
                    RegistrySnapshot {
                        hive: RegHive::Hkcu,
                        key_path: "Software\\Sample".to_string(),
                        value_name: "Flag".to_string(),
                        key_existed: true,
                        existed: true,
                        data: Some(RegData::Dword(1)),
                    },
                    RegistrySnapshot {
                        hive: RegHive::Hklm,
                        key_path: "SOFTWARE\\Sample".to_string(),
                        value_name: "Blob".to_string(),
                        key_existed: false,
                        existed: true,
                        data: Some(RegData::Binary(vec![1, 2, 3])),
                    },
                    RegistrySnapshot {
                        hive: RegHive::Hkcu,
                        key_path: "Software\\Sample".to_string(),
                        value_name: "Missing".to_string(),
                        key_existed: true,
                        existed: false,
                        data: None,
                    },
                    RegistrySnapshot {
                        hive: RegHive::Hkcu,
                        key_path: "Software\\Sample".to_string(),
                        value_name: "".to_string(),
                        key_existed: true,
                        existed: true,
                        data: Some(RegData::MultiSz(vec!["a".to_string(), "b".to_string()])),
                    },
                ],
            },
        }
    }

    #[test]
    fn backup_document_json_round_trips_registry() {
        let doc = sample_registry_doc();
        let text = doc.to_json_string().unwrap();
        let parsed = BackupDocument::from_json_str(&text).unwrap();
        assert_eq!(parsed, doc);
        let value: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["version"], json!(1));
        assert_eq!(value["kind"], json!("registry"));
        assert_eq!(value["values"][1]["data"], json!("010203"));
    }

    #[test]
    fn backup_document_json_round_trips_powercfg() {
        let doc = BackupDocument {
            tweak_id: "gaming-pcie-aspm".to_string(),
            tweak_name: "PCIe Link State Power Management Off".to_string(),
            exported_at_unix: 123,
            exported_at: crate::util::display_timestamp_for_secs(123),
            payload: BackupPayload::Power {
                aspm: PowerSnapshot {
                    scheme_guid: "381b4222-f694-41f0-9685-ff5bb260df2e".to_string(),
                    ac: Some(2),
                    dc: None,
                },
            },
        };
        let text = doc.to_json_string().unwrap();
        assert_eq!(BackupDocument::from_json_str(&text).unwrap(), doc);
    }

    #[test]
    fn backup_document_rejects_bad_json() {
        assert!(BackupDocument::from_json_str("not json").is_err());
        assert!(BackupDocument::from_json_str(r#"{"version":2}"#).is_err());
        let bad_value = json!({
            "version": 1,
            "tweak_id": "x",
            "tweak_name": "x",
            "exported_at_unix": 1,
            "exported_at": "now",
            "kind": "registry",
            "branches": [],
            "values": [{
                "hive": "HKCU", "key_path": "Software\\X", "value_name": "V",
                "key_existed": true, "existed": true,
                "value_type": "REG_DWORD", "data": "oops"
            }]
        });
        assert!(BackupDocument::from_json(&bad_value).is_err());
    }

    #[test]
    fn backup_document_file_helpers_round_trip_and_cleanup() {
        let dir = temp_test_dir("backup-file");
        let doc = sample_registry_doc();
        let base = unique_backup_base(&dir, &doc.tweak_id, doc.exported_at_unix);
        let path = write_backup_document(&dir, &base, &doc).unwrap();
        assert!(path.exists());
        let loaded = load_backup_document(&path).unwrap();
        assert_eq!(loaded, doc);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn latest_backup_ignores_other_ids_and_reverted_files() {
        let dir = temp_test_dir("latest-backup");
        let id = "gaming-hags";
        fs::write(dir.join(format!("tweak-{id}-100.json")), "{}").unwrap();
        fs::write(dir.join(format!("tweak-{id}-200.json")), "{}").unwrap();
        fs::write(dir.join(format!("tweak-{id}-300.json.reverted")), "{}").unwrap();
        fs::write(dir.join("tweak-gaming-hags-extra-999.json"), "{}").unwrap();
        fs::write(dir.join("tweak-gaming-hags-notanumber.json"), "{}").unwrap();
        let latest = latest_backup_in_dir(&dir, id).unwrap();
        assert_eq!(
            latest.file_name().unwrap().to_string_lossy(),
            "tweak-gaming-hags-200.json"
        );
        assert!(latest_backup_in_dir(&dir, "missing").is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn unique_backup_base_skips_existing_files() {
        let dir = temp_test_dir("unique-base");
        fs::write(dir.join("tweak-x-10.json"), "{}").unwrap();
        fs::write(dir.join("tweak-x-10-1.json"), "{}").unwrap();
        assert_eq!(unique_backup_base(&dir, "x", 10), "tweak-x-10-2");
        assert_eq!(unique_backup_base(&dir, "y", 10), "tweak-y-10");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn consume_backup_renames_so_it_is_not_revertable_again() {
        let dir = temp_test_dir("consume");
        let path = dir.join("tweak-x-50.json");
        fs::write(&path, "{}").unwrap();
        assert!(latest_backup_in_dir(&dir, "x").is_some());
        consume_backup(&path).unwrap();
        assert!(!path.exists());
        assert!(dir.join("tweak-x-50.json.reverted").exists());
        assert!(latest_backup_in_dir(&dir, "x").is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn powercfg_list_parser_reads_guid_name_and_active_marker() {
        let sample = "Existing Power Schemes (* Active)\r\n-----------------------------------\r\nPower Scheme GUID: 381b4222-f694-41f0-9685-ff5bb260df2e  (Balanced) *\r\nPower Scheme GUID: 8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c  (High performance)\r\nPower Scheme GUID: a1841308-3541-4fab-bc81-f71556f20b4a  (Power saver)\r\n";
        let plans = parse_powercfg_list(sample);
        assert_eq!(plans.len(), 3);
        assert_eq!(plans[0].guid, "381b4222-f694-41f0-9685-ff5bb260df2e");
        assert_eq!(plans[0].name, "Balanced");
        assert!(plans[0].active);
        assert_eq!(plans[1].name, "High performance");
        assert!(!plans[1].active);
        assert_eq!(plans[2].name, "Power saver");
        assert_eq!(
            parse_active_scheme(sample).as_deref(),
            Some("381b4222-f694-41f0-9685-ff5bb260df2e")
        );
        assert!(parse_powercfg_list("no plans here").is_empty());
        assert!(parse_active_scheme("").is_none());
    }

    #[test]
    fn powercfg_list_parser_accepts_braced_guid_and_deduplicates() {
        let sample = "Power Scheme GUID: {E9A42B02-D5DF-448D-AA00-03F14749EB61} (Ultimate Performance)\nPower Scheme GUID: e9a42b02-d5df-448d-aa00-03f14749eb61 (Duplicate) *\n";
        let plans = parse_powercfg_list(sample);
        assert_eq!(plans.len(), 1);
        assert_eq!(plans[0].guid, "e9a42b02-d5df-448d-aa00-03f14749eb61");
        assert_eq!(plans[0].name, "Ultimate Performance");
        assert!(!plans[0].active);
    }

    #[test]
    fn guid_validation_is_strict() {
        assert!(is_valid_guid("381b4222-f694-41f0-9685-ff5bb260df2e"));
        assert_eq!(
            normalize_guid(" {E9A42B02-D5DF-448D-AA00-03F14749EB61} ").as_deref(),
            Some("e9a42b02-d5df-448d-aa00-03f14749eb61")
        );
        assert!(normalize_guid("381b4222f69441f09685ff5bb260df2e").is_none());
        assert!(normalize_guid("381b4222-f694-41f0-9685-ff5bb260df2g").is_none());
        assert!(normalize_guid("").is_none());
        assert!(normalize_guid("381b4222-f694-41f0-9685-ff5bb260df2e; calc").is_none());
    }

    #[test]
    fn aspm_parser_reads_ac_and_dc_hex_values() {
        let sample = "Power Scheme GUID: 381b4222-f694-41f0-9685-ff5bb260df2e  (Balanced)\r\n  Subgroup GUID: 501a4d13-42af-4429-9fd1-a8218c268e20  (PCI Express)\r\n    Power Setting GUID: ee12f906-d277-404b-b6da-e5fa1a576df5  (Link State Power Management)\r\n      Current AC Power Setting Index: 0x00000002\r\n      Current DC Power Setting Index: 0x00000001\r\n";
        let state = parse_aspm_query(sample);
        assert_eq!(state.ac, Some(2));
        assert_eq!(state.dc, Some(1));
        assert_eq!(state, AspmState { ac: Some(2), dc: Some(1) });
        let decimal = "Current AC Power Setting Index: 0\nCurrent DC Power Setting Index: 2\n";
        assert_eq!(
            parse_aspm_query(decimal),
            AspmState {
                ac: Some(0),
                dc: Some(2)
            }
        );
        assert_eq!(parse_aspm_query("nothing"), AspmState::default());
    }

    #[test]
    fn protection_evaluation_handles_policy_and_unknowns() {
        assert_eq!(evaluate_protection(Some(1), None, Some(1)), Some(false));
        assert_eq!(evaluate_protection(None, Some(1), Some(1)), Some(false));
        assert_eq!(evaluate_protection(None, None, Some(0)), None);
        assert_eq!(evaluate_protection(None, None, Some(1)), Some(true));
        assert_eq!(evaluate_protection(None, Some(0), Some(2)), Some(true));
        assert_eq!(evaluate_protection(None, None, None), None);
        assert_eq!(evaluate_protection(Some(0), None, None), None);
    }

    #[test]
    fn activity_formatting_sanitizes_and_timestamps() {
        let line = format_activity_entry(1_797_780_645, "Applied | Test\r\nTweak");
        assert!(line.starts_with("2026-12-20 15:30:45 UTC | "));
        assert_eq!(line, "2026-12-20 15:30:45 UTC | Applied | Test Tweak");
        let long = "x".repeat(700);
        assert_eq!(
            sanitize_activity_message(&long).chars().count(),
            500
        );
    }

    #[test]
    fn activity_log_reads_newest_first_and_respects_limit() {
        let dir = temp_test_dir("activity");
        let path = dir.join("nested").join("activity.log");
        append_activity_to(&path, "first", 10).unwrap();
        append_activity_to(&path, "second", 20).unwrap();
        append_activity_to(&path, "third", 30).unwrap();
        let all = read_activity_from(&path, 10);
        assert_eq!(all.len(), 3);
        assert!(all[0].contains("| third"));
        assert!(all[1].contains("| second"));
        assert!(all[2].contains("| first"));
        let limited = read_activity_from(&path, 2);
        assert_eq!(limited.len(), 2);
        assert!(limited[0].contains("| third"));
        assert!(read_activity_from(&path, 0).is_empty());
        assert!(read_activity_from(&dir.join("missing.log"), 5).is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn classic_context_menu_plan_creates_empty_default_value() {
        let plans = registry_plans("enthusiast-classic-context-menu").unwrap();
        assert_eq!(plans.len(), 1);
        assert_eq!(plans[0].key, CLASSIC_CONTEXT_KEY);
        assert_eq!(plans[0].value, "");
        assert_eq!(plans[0].desired, RegData::Sz(String::new()));
    }

    #[test]
    fn visual_effects_preset_keeps_font_smoothing() {
        let plans = registry_plans("slow-visual-effects").unwrap();
        let font = plans
            .iter()
            .find(|plan| plan.key == "Control Panel\\Desktop" && plan.value == "FontSmoothing")
            .expect("font smoothing value");
        assert_eq!(font.desired, RegData::Sz("2".to_string()));
        let min_animate = plans
            .iter()
            .find(|plan| plan.value == "MinAnimate")
            .expect("min animate value");
        assert_eq!(min_animate.desired, RegData::Sz("0".to_string()));
        let preset = plans
            .iter()
            .find(|plan| plan.value == "VisualFXSetting")
            .unwrap();
        assert_eq!(preset.desired, RegData::Dword(3));
    }
}
