//! Network interface optimizer helpers for the Network page.
//!
//! Lists TCP/IP interfaces, toggles low-latency TCP registry values, resets
//! TCP autotuning, flushes the DNS cache, and resets Winsock. Registry changes,
//! autotuning resets, and Winsock resets need administrator rights and are
//! always driven by an explicit user action. Streaming helpers run on a
//! background thread and report output as it arrives.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read};
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use winreg::enums::*;
use winreg::RegKey;

use crate::winutil;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const STREAM_TIMEOUT: Duration = Duration::from_secs(120);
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

fn spawn_line_reader<R>(
    reader: R,
    is_stderr: bool,
    tx: mpsc::Sender<(bool, String)>,
) -> thread::JoinHandle<()>
where
    R: Read + Send + 'static,
{
    thread::spawn(move || {
        let mut reader = BufReader::new(reader);
        let mut buffer = Vec::new();
        loop {
            buffer.clear();
            match reader.read_until(b'\n', &mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    while matches!(buffer.last(), Some(&b'\n') | Some(&b'\r')) {
                        buffer.pop();
                    }
                    let line = String::from_utf8_lossy(&buffer).into_owned();
                    if line.trim().is_empty() {
                        continue;
                    }
                    if tx.send((is_stderr, line)).is_err() {
                        break;
                    }
                }
            }
        }
    })
}

/// Keep the last few non-empty lines so error messages stay short but useful.
fn output_tail(output: &str) -> String {
    const MAX_LINES: usize = 8;
    const MAX_CHARS: usize = 800;
    let lines: Vec<&str> = output
        .lines()
        .map(str::trim_end)
        .filter(|line| !line.trim().is_empty())
        .collect();
    let start = lines.len().saturating_sub(MAX_LINES);
    let mut tail = lines[start..].join("\n");
    let chars: Vec<char> = tail.chars().collect();
    if chars.len() > MAX_CHARS {
        tail = chars[chars.len() - MAX_CHARS..].iter().collect();
    }
    tail
}

fn command_failure(label: &str, exit_code: i32, output: &str) -> String {
    let tail = output_tail(output);
    if tail.is_empty() {
        format!("{label} failed (exit code {exit_code}).")
    } else {
        format!("{label} failed (exit code {exit_code}):\n{tail}")
    }
}

fn run_streaming_with_timeout(
    program: &str,
    args: &[&str],
    timeout: Duration,
    on_output: &mut dyn FnMut(String),
) -> Result<(i32, String), String> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|error| format!("Could not start {program}: {error}"))?;

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| format!("Could not capture output from {program}."))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| format!("Could not capture output from {program}."))?;
    let (tx, rx) = mpsc::channel();
    // Both reader threads own the only senders, so the channel disconnects
    // once both pipes reach end of file.
    let stdout_reader = spawn_line_reader(stdout, false, tx.clone());
    let stderr_reader = spawn_line_reader(stderr, true, tx);

    let deadline = Instant::now() + timeout;
    let mut combined = String::new();
    let mut readers_done = false;
    while !readers_done {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            let _ = child.kill();
            let _ = child.wait();
            let _ = stdout_reader.join();
            let _ = stderr_reader.join();
            let tail = output_tail(&combined);
            let mut message = format!(
                "{program} timed out after {} seconds.",
                timeout.as_secs()
            );
            if !tail.is_empty() {
                message.push_str("\nLast output:\n");
                message.push_str(&tail);
            }
            return Err(message);
        }
        let wait = remaining.min(Duration::from_millis(50));
        match rx.recv_timeout(wait) {
            Ok((is_stderr, line)) => {
                let display = if is_stderr {
                    format!("[stderr] {line}")
                } else {
                    line
                };
                if !combined.is_empty() {
                    combined.push('\n');
                }
                combined.push_str(&display);
                on_output(display);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                readers_done = true;
            }
        }
    }
    let _ = stdout_reader.join();
    let _ = stderr_reader.join();

    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let tail = output_tail(&combined);
                    let mut message = format!(
                        "{program} timed out after {} seconds.",
                        timeout.as_secs()
                    );
                    if !tail.is_empty() {
                        message.push_str("\nLast output:\n");
                        message.push_str(&tail);
                    }
                    return Err(message);
                }
                thread::sleep(Duration::from_millis(20));
            }
            Err(error) => {
                return Err(format!("Could not read the exit status of {program}: {error}"));
            }
        }
    };
    Ok((status.code().unwrap_or(-1), combined))
}

/// Run a system tool while streaming each combined stdout/stderr line to
/// `on_output` as it arrives. The caller runs this on a background thread.
pub fn run_streaming(
    program: &str,
    args: &[&str],
    on_output: &mut dyn FnMut(String),
) -> Result<(i32, String), String> {
    run_streaming_with_timeout(program, args, STREAM_TIMEOUT, on_output)
}

/// Flush the DNS resolver cache, streaming `ipconfig` output as it arrives.
pub fn flush_dns_streaming(on_output: &mut dyn FnMut(String)) -> Result<String, String> {
    let program = winutil::system32_dir().join("ipconfig.exe");
    let (exit_code, output) = run_streaming(&program.to_string_lossy(), &["/flushdns"], on_output)?;
    if exit_code == 0 {
        Ok("The DNS resolver cache was flushed.".to_string())
    } else {
        Err(command_failure("ipconfig /flushdns", exit_code, &output))
    }
}

/// Reset the Winsock catalog, streaming `netsh` output as it arrives. This
/// needs Administrator rights; a restart may be needed afterwards.
pub fn reset_winsock_streaming(on_output: &mut dyn FnMut(String)) -> Result<String, String> {
    if !winutil::is_elevated() {
        return Err(
            "Administrator rights are required to reset Winsock. Run Ferrite as Administrator, then try again."
                .to_string(),
        );
    }
    let program = winutil::system32_dir().join("netsh.exe");
    let (exit_code, output) = run_streaming(
        &program.to_string_lossy(),
        &["winsock", "reset"],
        on_output,
    )?;
    if exit_code == 0 {
        Ok("Winsock was reset. Restart your PC to finish applying the change.".to_string())
    } else {
        Err(command_failure("netsh winsock reset", exit_code, &output))
    }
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

    #[test]
    fn command_failure_keeps_exit_code_and_tail() {
        let lines: Vec<String> = (1..=12).map(|index| format!("line {index}")).collect();
        let message = command_failure("demo tool", 5, &lines.join("\r\n"));
        assert!(message.contains("demo tool failed (exit code 5)"));
        assert!(message.contains("line 12"));
        assert!(message.contains("line 5"));
        assert!(!message.contains("line 4"));
        assert_eq!(output_tail("  \n\n"), "");
        assert_eq!(command_failure("demo", 1, ""), "demo failed (exit code 1).");
    }

    #[test]
    fn streaming_forwards_lines_and_keeps_exit_code() {
        let script = "echo first & echo second 1>&2 & exit /b 7";
        let mut streamed = Vec::new();
        let result = run_streaming_with_timeout(
            "cmd.exe",
            &["/C", script],
            Duration::from_secs(15),
            &mut |line| streamed.push(line),
        );
        let (code, output) = result.expect("cmd.exe should stream its output");
        assert_eq!(code, 7);
        assert!(output.contains("first"));
        assert!(output.contains("[stderr] second"));
        assert_eq!(streamed, output.lines().map(str::to_string).collect::<Vec<_>>());
        assert!(streamed.iter().all(|line| !line.ends_with('\r')));
    }
}
