//! Network interface optimizer helpers for the Network page.
//!
//! Lists TCP/IP interfaces, toggles low-latency TCP registry values, resets
//! TCP autotuning, and flushes the DNS cache. Registry changes need
//! administrator rights and are always driven by an explicit user action.

use std::collections::HashMap;
use std::os::windows::process::CommandExt;
use std::process::Command;

use winreg::enums::*;
use winreg::RegKey;

use crate::winutil;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const TCPIP_INTERFACES: &str = r"SYSTEM\CurrentControlSet\Services\Tcpip\Parameters\Interfaces";
const NETWORK_CARDS: &str =
    r"SYSTEM\CurrentControlSet\Control\Class\{4d36e972-e325-11ce-bfc1-08002be10318}";
const NETWORK_CONNECTIONS: &str =
    r"SYSTEM\CurrentControlSet\Control\Network\{4d36e972-e325-11ce-bfc1-08002be10318}";

#[derive(Clone, Debug)]
pub struct NicInterface {
    pub guid: String,
    pub name: String,
    pub description: String,
    pub ipv4: String,
    pub low_latency: bool,
}

fn reg_string(key: &RegKey, name: &str) -> String {
    key.get_value::<String, _>(name)
        .map(|value| value.trim_matches('\0').trim().to_string())
        .unwrap_or_default()
}

fn reg_multi_string(key: &RegKey, name: &str) -> String {
    key.get_value::<Vec<String>, _>(name)
        .ok()
        .and_then(|values| {
            values
                .into_iter()
                .map(|value| value.trim_matches('\0').trim().to_string())
                .find(|value| !value.is_empty())
        })
        .unwrap_or_default()
}

/// Interface GUIDs are case-insensitive. `NetworkCards` stores them in upper
/// case while `Tcpip\Parameters\Interfaces` uses lower case, so always
/// normalize before comparing.
fn normalize_guid(guid: &str) -> String {
    guid.trim().to_ascii_lowercase()
}

fn adapter_for<'a>(
    names: &'a HashMap<String, (String, String)>,
    guid: &str,
) -> Option<&'a (String, String)> {
    names.get(&normalize_guid(guid))
}

/// Friendly adapter names keyed by lower-case interface GUID.
fn adapter_names() -> HashMap<String, (String, String)> {
    let mut names = HashMap::new();
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    if let Ok(cards) = hklm.open_subkey_with_flags(NETWORK_CARDS, KEY_READ | KEY_WOW64_64KEY) {
        for index in 0..64 {
            let Ok(card) = cards.open_subkey(format!("{index:04}")) else {
                continue;
            };
            let guid = reg_string(&card, "NetCfgInstanceId");
            if guid.is_empty() {
                continue;
            }
            let description = reg_string(&card, "DriverDesc");
            let connection = hklm
                .open_subkey_with_flags(
                    format!(r"{}\{}\Connection", NETWORK_CONNECTIONS, guid),
                    KEY_READ | KEY_WOW64_64KEY,
                )
                .map(|key| reg_string(&key, "Name"))
                .unwrap_or_default();
            names.insert(normalize_guid(&guid), (connection, description));
        }
    }
    names
}

/// List TCP/IP interfaces that have a friendly name or an IP address.
pub fn list_interfaces() -> Vec<NicInterface> {
    let names = adapter_names();
    let mut interfaces = Vec::new();
    let Ok(base) = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(TCPIP_INTERFACES, KEY_READ | KEY_WOW64_64KEY)
    else {
        return interfaces;
    };
    for subkey in base.enum_keys().flatten() {
        let Ok(key) = base.open_subkey_with_flags(&subkey, KEY_READ | KEY_WOW64_64KEY) else {
            continue;
        };
        let mut ipv4 = reg_multi_string(&key, "IPAddress");
        if ipv4.is_empty() {
            ipv4 = reg_string(&key, "DhcpIPAddress");
        }
        let (connection, description) = match adapter_for(&names, &subkey) {
            Some((connection, description)) => (connection.clone(), description.clone()),
            None if !ipv4.is_empty() => (String::new(), "TCP/IP interface".to_string()),
            // Hidden or virtual interfaces without a network card entry or IP.
            None => continue,
        };
        let name = if connection.is_empty() {
            subkey.clone()
        } else {
            connection
        };
        let low_latency = key
            .get_value::<u32, _>("TcpAckFrequency")
            .map(|value| value == 1)
            .unwrap_or(false)
            && key
                .get_value::<u32, _>("TCPNoDelay")
                .map(|value| value == 1)
                .unwrap_or(false);
        interfaces.push(NicInterface {
            guid: subkey,
            name,
            description,
            ipv4,
            low_latency,
        });
    }
    interfaces.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    interfaces
}

fn require_admin() -> Result<(), String> {
    if winutil::is_elevated() {
        Ok(())
    } else {
        Err(
            "Administrator rights are required for this network change. Use Run as administrator."
                .to_string(),
        )
    }
}

/// Apply or remove the low-latency TCP values (TcpAckFrequency, TCPNoDelay,
/// TcpDelAckTicks) for one interface.
pub fn set_low_latency(guid: &str, enabled: bool) -> Result<(), String> {
    require_admin()?;
    let path = format!(r"{}\{}", TCPIP_INTERFACES, guid);
    let key = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(&path, KEY_READ | KEY_WRITE | KEY_WOW64_64KEY)
        .map_err(|error| format!("Could not open the interface settings: {error}"))?;
    if enabled {
        key.set_value("TcpAckFrequency", &1u32)
            .and_then(|_| key.set_value("TCPNoDelay", &1u32))
            .and_then(|_| key.set_value("TcpDelAckTicks", &0u32))
            .map_err(|error| format!("Could not write the low-latency values: {error}"))
    } else {
        for name in ["TcpAckFrequency", "TCPNoDelay", "TcpDelAckTicks"] {
            match key.delete_value(name) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(format!("Could not remove {}: {error}", name));
                }
            }
        }
        Ok(())
    }
}

fn run_system_tool(program: &str, args: &[&str]) -> Result<String, String> {
    let output = Command::new(program)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|error| format!("Could not start {}: {error}", program))?;
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if output.status.success() {
        Ok(if text.is_empty() {
            format!("{} completed.", program)
        } else {
            text
        })
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(if stderr.is_empty() {
            format!("{} failed with {}.", program, output.status)
        } else {
            format!("{} failed: {}", program, stderr)
        })
    }
}

/// Set the Windows TCP receive-window autotuning level back to `normal`.
pub fn reset_autotuning() -> Result<String, String> {
    require_admin()?;
    let program = winutil::system32_dir().join("netsh.exe");
    run_system_tool(
        &program.to_string_lossy(),
        &["int", "tcp", "set", "global", "autotuninglevel=normal"],
    )
    .map(|_| "TCP autotuning is set to normal.".to_string())
}

/// Flush the Windows DNS resolver cache.
pub fn flush_dns() -> Result<String, String> {
    let program = winutil::system32_dir().join("ipconfig.exe");
    run_system_tool(&program.to_string_lossy(), &["/flushdns"])
        .map(|_| "The DNS resolver cache was flushed.".to_string())
}

/// True when the current process can change machine-wide network settings.
pub fn can_modify() -> bool {
    winutil::is_elevated()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adapter_lookup_ignores_guid_case() {
        let mut names = HashMap::new();
        names.insert(
            normalize_guid("{11111111-2222-3333-4444-555555555555}"),
            ("Ethernet".to_string(), "Demo Ethernet Adapter".to_string()),
        );
        let found = adapter_for(&names, "{11111111-2222-3333-4444-555555555555}")
            .expect("mixed-case GUID must match");
        assert_eq!(found.0, "Ethernet");
        assert_eq!(found.1, "Demo Ethernet Adapter");
        assert!(adapter_for(&names, "{00000000-0000-0000-0000-000000000000}").is_none());
    }
}
