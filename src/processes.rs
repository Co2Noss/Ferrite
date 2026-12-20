//! Running process enumeration and executable SHA-256 hashing.
//!
//! Enumeration uses the native Toolhelp snapshot API and hashes executables in
//! a background worker (driven by the UI). Hashing is shared by path so
//! processes backed by the same executable are only read once.

use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
#[cfg(windows)]
use std::io::Write;
use std::path::{Path, PathBuf};

/// State of the SHA-256 hash for a single process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HashState {
    /// Waiting in the background hashing queue.
    Pending,
    /// Currently being read and hashed.
    Hashing,
    /// Lowercase hexadecimal SHA-256 digest.
    Ready(String),
    /// The image could not be opened, read, or resolved.
    Unavailable(String),
}

impl HashState {
    pub fn ready_hash(&self) -> Option<&str> {
        match self {
            HashState::Ready(hash) => Some(hash.as_str()),
            _ => None,
        }
    }
}

/// One running process as shown in the process table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessInfo {
    pub pid: u32,
    pub parent_pid: u32,
    pub name: String,
    pub path: Option<PathBuf>,
    pub hash: HashState,
}

/// Events emitted by [`hash_processes`] for a background worker to forward.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HashEvent {
    Hashing { pid: u32, path: PathBuf },
    Hashed {
        pid: u32,
        path: PathBuf,
        result: Result<String, String>,
    },
}

/// Compute the lowercase hexadecimal SHA-256 digest of a file using streaming I/O.
pub fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file = File::open(path).map_err(|err| format!("Could not open file: {err}"))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1024 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|err| format!("Could not read file: {err}"))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn path_cache_key(path: &Path) -> String {
    // Windows paths are case-insensitive. Lowercasing keeps duplicate processes
    // (for example many svchost.exe instances) on one read.
    path.to_string_lossy().to_lowercase()
}

/// Hash each process executable, emitting progress events through `emit`.
///
/// Duplicate image paths reuse a cached result. If `emit` returns `false`, the
/// worker stops early (for example because the UI started a newer refresh).
/// Returns `true` when every process was handled.
pub fn hash_processes<F>(processes: &[ProcessInfo], mut emit: F) -> bool
where
    F: FnMut(HashEvent) -> bool,
{
    let mut cache: HashMap<String, Result<String, String>> = HashMap::new();
    for process in processes {
        let Some(path) = process.path.as_ref() else {
            continue;
        };
        let key = path_cache_key(path);
        if let Some(cached) = cache.get(&key) {
            if !emit(HashEvent::Hashed {
                pid: process.pid,
                path: path.clone(),
                result: cached.clone(),
            }) {
                return false;
            }
            continue;
        }

        if !emit(HashEvent::Hashing {
            pid: process.pid,
            path: path.clone(),
        }) {
            return false;
        }
        let result = sha256_file(path);
        cache.insert(key, result.clone());
        if !emit(HashEvent::Hashed {
            pid: process.pid,
            path: path.clone(),
            result,
        }) {
            return false;
        }
    }
    true
}

/// Enumerate running processes with their PID, parent PID, name, and image path.
///
/// `hash` starts as `Pending` when a path is available, or `Unavailable` for
/// protected processes whose path cannot be queried.
#[cfg(windows)]
pub fn enumerate_processes() -> Result<Vec<ProcessInfo>, String> {
    use std::mem::size_of;
    use windows::core::PWSTR;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    unsafe fn image_path(pid: u32) -> Option<PathBuf> {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buffer = vec![0u16; 32_768];
        let mut length = buffer.len() as u32;
        let result = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut length,
        );
        let _ = CloseHandle(handle);
        if result.is_ok() && length > 0 {
            buffer.truncate(length as usize);
            Some(PathBuf::from(String::from_utf16_lossy(&buffer)))
        } else {
            None
        }
    }

    let processes = unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)
            .map_err(|err| format!("Could not enumerate processes: {err}"))?;
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut processes = Vec::new();
        let mut has_entry = Process32FirstW(snapshot, &mut entry).is_ok();
        while has_entry {
            let name_end = entry
                .szExeFile
                .iter()
                .position(|&unit| unit == 0)
                .unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..name_end]);
            let pid = entry.th32ProcessID;
            let path = image_path(pid);
            let hash = match &path {
                Some(_) => HashState::Pending,
                None => HashState::Unavailable(
                    "Path unavailable (protected process or access denied)".to_string(),
                ),
            };
            processes.push(ProcessInfo {
                pid,
                parent_pid: entry.th32ParentProcessID,
                name,
                path,
                hash,
            });
            has_entry = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
        processes
    };

    // `processes` is shadowed above inside the unsafe block; return sorted list.
    let mut processes = processes;
    processes.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.pid.cmp(&b.pid))
    });
    Ok(processes)
}

/// Human-readable table value for a process hash state.
pub fn hash_display(hash: &HashState) -> String {
    match hash {
        HashState::Pending => "Queued…".to_string(),
        HashState::Hashing => "Hashing…".to_string(),
        HashState::Ready(value) => {
            if value.len() >= 16 {
                format!("{}…{}", &value[..8], &value[value.len() - 8..])
            } else {
                value.clone()
            }
        }
        HashState::Unavailable(_) => "Unavailable".to_string(),
    }
}

/// Write all bytes to a file, creating parent folders as needed.
#[cfg(windows)]
pub(crate) fn write_text_file(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("Could not create {}: {err}", parent.display()))?;
    }
    let mut file = File::create(path)
        .map_err(|err| format!("Could not create {}: {err}", path.display()))?;
    file.write_all(text.as_bytes())
        .map_err(|err| format!("Could not write {}: {err}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_file(label: &str, bytes: &[u8]) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = env::temp_dir().join(format!(
            "ferrite-hash-test-{}-{}-{}.bin",
            label,
            std::process::id(),
            nanos
        ));
        std::fs::write(&path, bytes).expect("write temp file");
        path
    }

    #[test]
    fn hashes_known_sha256_vectors() {
        let abc = temp_file("abc", b"abc");
        assert_eq!(
            sha256_file(&abc).expect("hash abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        std::fs::remove_file(&abc).expect("remove temp file");

        let empty = temp_file("empty", b"");
        assert_eq!(
            sha256_file(&empty).expect("hash empty"),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        std::fs::remove_file(&empty).expect("remove temp file");
    }

    #[test]
    fn missing_file_reports_error() {
        let missing = env::temp_dir().join("ferrite-hash-test-does-not-exist.bin");
        let error = sha256_file(&missing).expect_err("missing file must fail");
        assert!(error.contains("Could not open file"));
    }

    #[test]
    fn hash_processes_reuses_cached_hash_for_duplicate_paths() {
        let file = temp_file("shared", b"abc");
        let other = temp_file("other", b"");
        let processes = vec![
            ProcessInfo {
                pid: 10,
                parent_pid: 1,
                name: "a.exe".into(),
                path: Some(file.clone()),
                hash: HashState::Pending,
            },
            ProcessInfo {
                pid: 11,
                parent_pid: 1,
                name: "a.exe".into(),
                path: Some(file.clone()),
                hash: HashState::Pending,
            },
            ProcessInfo {
                pid: 12,
                parent_pid: 1,
                name: "b.exe".into(),
                path: Some(other.clone()),
                hash: HashState::Pending,
            },
            ProcessInfo {
                pid: 4,
                parent_pid: 0,
                name: "System".into(),
                path: None,
                hash: HashState::Unavailable("protected".into()),
            },
        ];

        let mut events = Vec::new();
        let completed = hash_processes(&processes, |event| {
            events.push(event);
            true
        });
        assert!(completed);

        let hashing_events: Vec<_> = events
            .iter()
            .filter(|event| matches!(event, HashEvent::Hashing { .. }))
            .collect();
        assert_eq!(hashing_events.len(), 2, "duplicate path must not be read twice");

        let hashed: Vec<_> = events
            .iter()
            .filter_map(|event| match event {
                HashEvent::Hashed { pid, result, .. } => Some((*pid, result.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(hashed.len(), 3);
        assert_eq!(hashed[0].0, 10);
        assert_eq!(
            hashed[0].1.as_deref().expect("hash"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(hashed[1].0, 11);
        assert_eq!(
            hashed[1].1.as_deref().expect("cached hash"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            hashed[2].1.as_deref().expect("empty hash"),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );

        std::fs::remove_file(&file).expect("remove temp file");
        std::fs::remove_file(&other).expect("remove temp file");
    }

    #[test]
    fn hash_processes_stops_when_receiver_is_gone() {
        let file = temp_file("stop", b"abc");
        let processes = vec![
            ProcessInfo {
                pid: 1,
                parent_pid: 0,
                name: "a.exe".into(),
                path: Some(file.clone()),
                hash: HashState::Pending,
            },
            ProcessInfo {
                pid: 2,
                parent_pid: 0,
                name: "b.exe".into(),
                path: Some(file.clone()),
                hash: HashState::Pending,
            },
        ];
        let mut calls = 0;
        let completed = hash_processes(&processes, |_| {
            calls += 1;
            calls < 2
        });
        assert!(!completed);
        assert_eq!(calls, 2);
        std::fs::remove_file(&file).expect("remove temp file");
    }

    #[test]
    fn hash_display_abbreviates_full_digest() {
        let full = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(
            hash_display(&HashState::Ready(full.to_string())),
            "ba7816bf…f20015ad"
        );
        assert_eq!(hash_display(&HashState::Pending), "Queued…");
        assert_eq!(hash_display(&HashState::Hashing), "Hashing…");
        assert_eq!(
            hash_display(&HashState::Unavailable("no".into())),
            "Unavailable"
        );
    }
}
