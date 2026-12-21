//! Running process enumeration and executable SHA-256 hashing.
//!
//! Enumeration uses the native Toolhelp snapshot API and hashes executables in
//! a background worker (driven by the UI). Hashing is shared by path so
//! processes backed by the same executable are only read once.

use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::cmp::Ordering;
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

/// Live resource usage for one process, sampled on a background worker.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ResourceUsage {
    /// Share of total CPU capacity (all logical processors), in percent.
    pub cpu_percent: Option<f32>,
    /// Working set as a share of total physical memory, in percent.
    pub memory_percent: Option<f32>,
    /// Combined read and write I/O rate in bytes per second.
    pub disk_bytes_per_sec: Option<f64>,
    /// Combined send and receive rate in bytes per second. Filled by the
    /// network sampler; `None` when network tracking is unavailable.
    pub network_bytes_per_sec: Option<f64>,
}

/// CPU percent from a CPU-time delta (100 ns units) over elapsed wall time.
pub fn cpu_percent(delta_cpu_100ns: u64, elapsed_secs: f64, logical_cpus: u32) -> f32 {
    if elapsed_secs <= 0.0 || logical_cpus == 0 {
        return 0.0;
    }
    let cpu_secs = delta_cpu_100ns as f64 / 10_000_000.0;
    let percent = cpu_secs / (elapsed_secs * logical_cpus as f64) * 100.0;
    percent.clamp(0.0, 100.0) as f32
}

/// Working set as a share of total physical memory, in percent.
pub fn memory_percent(working_set_bytes: u64, total_physical_bytes: u64) -> f32 {
    if total_physical_bytes == 0 {
        return 0.0;
    }
    ((working_set_bytes as f64 / total_physical_bytes as f64) * 100.0).clamp(0.0, 100.0) as f32
}

/// Bytes per second from a byte delta over elapsed wall time.
pub fn bytes_per_sec(delta_bytes: u64, elapsed_secs: f64) -> f64 {
    if elapsed_secs <= 0.0 {
        0.0
    } else {
        delta_bytes as f64 / elapsed_secs
    }
}

/// Format an I/O rate for the process table.
pub fn format_io_rate(bytes_per_sec: f64) -> String {
    if !bytes_per_sec.is_finite() || bytes_per_sec <= 0.0 {
        return "0 B/s".to_string();
    }
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    if bytes_per_sec >= GB {
        format!("{:.1} GB/s", bytes_per_sec / GB)
    } else if bytes_per_sec >= MB {
        format!("{:.1} MB/s", bytes_per_sec / MB)
    } else if bytes_per_sec >= KB {
        format!("{:.1} KB/s", bytes_per_sec / KB)
    } else {
        format!("{:.0} B/s", bytes_per_sec)
    }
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
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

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
            let path = process_image_path(pid);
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

/// Per-process CPU, memory, and disk sampler. Keeps the previous counters so
/// each call reports the rate of change since the previous call.
#[cfg(windows)]
pub struct ResourceSampler {
    previous: HashMap<u32, PreviousCounters>,
    logical_cpus: u32,
    total_physical_bytes: u64,
    last_sample: Option<std::time::Instant>,
}

#[cfg(windows)]
#[derive(Clone, Copy)]
struct PreviousCounters {
    cpu: Option<u64>,
    io: Option<u64>,
}

#[cfg(windows)]
impl ResourceSampler {
    pub fn new() -> Self {
        use std::mem::size_of;
        use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

        let mut memory = MEMORYSTATUSEX {
            dwLength: size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        // SAFETY: `memory` is a valid, correctly sized MEMORYSTATUSEX for the call.
        let total_physical_bytes = unsafe { GlobalMemoryStatusEx(&mut memory) }
            .map(|_| memory.ullTotalPhys)
            .unwrap_or(0);
        Self {
            previous: HashMap::new(),
            logical_cpus: std::thread::available_parallelism()
                .map(|count| count.get() as u32)
                .unwrap_or(1),
            total_physical_bytes,
            last_sample: None,
        }
    }

    /// Sample every PID in `pids`. Processes that cannot be opened are
    /// returned with all values set to `None`.
    pub fn sample(&mut self, pids: &[u32]) -> HashMap<u32, ResourceUsage> {
        use std::mem::size_of;
        use windows::Win32::Foundation::{CloseHandle, FILETIME};
        use windows::Win32::System::ProcessStatus::{
            GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
        };
        use windows::Win32::System::Threading::{
            GetProcessIoCounters, GetProcessTimes, OpenProcess, IO_COUNTERS,
            PROCESS_QUERY_LIMITED_INFORMATION,
        };

        fn filetime_to_u64(value: &FILETIME) -> u64 {
            ((value.dwHighDateTime as u64) << 32) | value.dwLowDateTime as u64
        }

        let now = std::time::Instant::now();
        let elapsed = self
            .last_sample
            .map(|previous| now.duration_since(previous).as_secs_f64())
            .unwrap_or(0.0);
        self.last_sample = Some(now);

        let mut results = HashMap::with_capacity(pids.len());
        let mut next_previous = HashMap::with_capacity(pids.len());
        for &pid in pids {
            // SAFETY: every handle opened here is closed below on the same
            // path, and all out-pointers refer to initialized local structs.
            let usage = unsafe {
                let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
                else {
                    results.insert(pid, ResourceUsage::default());
                    continue;
                };

                let mut creation = FILETIME::default();
                let mut exit = FILETIME::default();
                let mut kernel = FILETIME::default();
                let mut user = FILETIME::default();
                let cpu_ok = GetProcessTimes(
                    handle,
                    &mut creation,
                    &mut exit,
                    &mut kernel,
                    &mut user,
                )
                .is_ok();
                let cpu_100ns = if cpu_ok {
                    filetime_to_u64(&kernel).saturating_add(filetime_to_u64(&user))
                } else {
                    0
                };

                let mut counters = PROCESS_MEMORY_COUNTERS {
                    cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
                    ..Default::default()
                };
                let memory_ok =
                    GetProcessMemoryInfo(handle, &mut counters, counters.cb).is_ok();

                let mut io = IO_COUNTERS::default();
                let io_ok = GetProcessIoCounters(handle, &mut io).is_ok();
                let io_bytes = io.ReadTransferCount.saturating_add(io.WriteTransferCount);

                let _ = CloseHandle(handle);

                let previous = self.previous.get(&pid).copied();
                let cpu_percent_value = if cpu_ok {
                    Some(
                        previous
                            .and_then(|previous| previous.cpu)
                            .filter(|_| elapsed > 0.0)
                            .map(|previous_cpu| {
                                cpu_percent(
                                    cpu_100ns.saturating_sub(previous_cpu),
                                    elapsed,
                                    self.logical_cpus,
                                )
                            })
                            .unwrap_or(0.0),
                    )
                } else {
                    None
                };
                let memory_percent_value = if memory_ok {
                    Some(memory_percent(
                        counters.WorkingSetSize as u64,
                        self.total_physical_bytes,
                    ))
                } else {
                    None
                };
                let disk_value = if io_ok {
                    Some(
                        previous
                            .and_then(|previous| previous.io)
                            .filter(|_| elapsed > 0.0)
                            .map(|previous_io| {
                                bytes_per_sec(io_bytes.saturating_sub(previous_io), elapsed)
                            })
                            .unwrap_or(0.0),
                    )
                } else {
                    None
                };

                if cpu_ok || io_ok {
                    next_previous.insert(
                        pid,
                        PreviousCounters {
                            cpu: cpu_ok.then_some(cpu_100ns),
                            io: io_ok.then_some(io_bytes),
                        },
                    );
                }

                ResourceUsage {
                    cpu_percent: cpu_percent_value,
                    memory_percent: memory_percent_value,
                    disk_bytes_per_sec: disk_value,
                    network_bytes_per_sec: None,
                }
            };
            results.insert(pid, usage);
        }
        self.previous = next_previous;
        results
    }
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

/// Outcome of asking Windows to end a set of processes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TerminateReport {
    /// Processes that Windows terminated.
    pub ended: Vec<u32>,
    /// PIDs that were already gone before the request.
    pub already_gone: Vec<u32>,
    /// PIDs that could not be ended, with a short reason.
    pub failed: Vec<(u32, String)>,
}

/// One process that the user confirmed ending.
///
/// `path` is the executable path when Windows provided one, and `name` is the
/// executable file name. Ferrite checks this identity again before ending the
/// PID, so a PID reused by a different app is not ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessTarget {
    pub pid: u32,
    pub name: String,
    pub path: Option<PathBuf>,
}

#[cfg(windows)]
fn image_path_from_handle(handle: windows::Win32::Foundation::HANDLE) -> Option<PathBuf> {
    use windows::core::PWSTR;
    use windows::Win32::System::Threading::{QueryFullProcessImageNameW, PROCESS_NAME_WIN32};
    let mut buffer = vec![0u16; 32_768];
    let mut length = buffer.len() as u32;
    let result = unsafe {
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut length,
        )
    };
    if result.is_ok() && length > 0 {
        buffer.truncate(length as usize);
        Some(PathBuf::from(String::from_utf16_lossy(&buffer)))
    } else {
        None
    }
}

/// Image path of a running process, when Windows allows querying it.
#[cfg(windows)]
pub fn process_image_path(pid: u32) -> Option<PathBuf> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let path = image_path_from_handle(handle);
    let _ = unsafe { CloseHandle(handle) };
    path
}

#[cfg(windows)]
fn snapshot_process_name(pid: u32) -> Option<String> {
    use std::mem::size_of;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }.ok()?;
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut found = None;
    let mut has_entry = unsafe { Process32FirstW(snapshot, &mut entry) }.is_ok();
    while has_entry {
        if entry.th32ProcessID == pid {
            let name_end = entry
                .szExeFile
                .iter()
                .position(|&unit| unit == 0)
                .unwrap_or(entry.szExeFile.len());
            found = Some(String::from_utf16_lossy(&entry.szExeFile[..name_end]));
            break;
        }
        has_entry = unsafe { Process32NextW(snapshot, &mut entry) }.is_ok();
    }
    let _ = unsafe { CloseHandle(snapshot) };
    found
}

/// End each process in `targets` after checking that its PID still belongs to
/// the same executable.
///
/// This opens each process with `PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION`
/// and calls `TerminateProcess`, like Task Manager's End task. Before ending a
/// process, Ferrite compares its current image path (or process name for
/// protected processes) with the confirmed target. A PID that is already gone
/// or now belongs to another app is not ended. PID 0 is never opened.
#[cfg(windows)]
pub fn terminate_processes(targets: &[ProcessTarget]) -> TerminateReport {
    use windows::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED, ERROR_INVALID_PARAMETER};
    use windows::Win32::System::Threading::{
        OpenProcess, TerminateProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
    };

    fn end_reason(err: windows::core::Error) -> String {
        if err.code() == ERROR_ACCESS_DENIED.to_hresult() {
            "Access denied. Run Ferrite as administrator, or the process is protected by Windows."
                .to_string()
        } else {
            format!("{err}")
        }
    }

    const MISMATCH: &str = "PID now belongs to a different process. Ferrite did not end it.";
    const UNVERIFIED: &str = "Could not verify this PID before ending it. Ferrite did not end it.";

    let mut report = TerminateReport::default();
    for target in targets {
        let pid = target.pid;
        if pid == 0 {
            report
                .failed
                .push((pid, "The System Idle Process cannot be ended.".to_string()));
            continue;
        }
        let handle = match unsafe {
            OpenProcess(PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
        } {
            Ok(handle) => handle,
            Err(err) => {
                if err.code() == ERROR_INVALID_PARAMETER.to_hresult() {
                    report.already_gone.push(pid);
                } else {
                    report.failed.push((pid, end_reason(err)));
                }
                continue;
            }
        };
        let identity = match &target.path {
            Some(expected) => match image_path_from_handle(handle) {
                Some(current) => {
                    let current = current.to_string_lossy().to_lowercase();
                    let expected = expected.to_string_lossy().to_lowercase();
                    if current == expected {
                        Ok(())
                    } else {
                        Err(MISMATCH)
                    }
                }
                None => Err(UNVERIFIED),
            },
            None => match snapshot_process_name(pid) {
                Some(current) if current.eq_ignore_ascii_case(&target.name) => Ok(()),
                Some(_) => Err(MISMATCH),
                None => Err(UNVERIFIED),
            },
        };
        if let Err(reason) = identity {
            let _ = unsafe { CloseHandle(handle) };
            report.failed.push((pid, reason.to_string()));
            continue;
        }
        let result = unsafe { TerminateProcess(handle, 1) };
        let _ = unsafe { CloseHandle(handle) };
        match result {
            Ok(()) => report.ended.push(pid),
            Err(err) => report.failed.push((pid, end_reason(err))),
        }
    }
    report
}

/// One row of the process tree view. Each process appears once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProcessTreeRow {
    pub pid: u32,
    /// 0 for top-level rows.
    pub depth: usize,
    /// Number of direct child processes in the snapshot.
    pub child_count: usize,
}

#[allow(clippy::too_many_arguments)]
fn visit_tree(
    index: usize,
    depth: usize,
    unique: &[&ProcessInfo],
    children: &HashMap<u32, Vec<usize>>,
    collapsed: &HashSet<u32>,
    visited: &mut [bool],
    rows: &mut Vec<ProcessTreeRow>,
) {
    if visited[index] {
        return;
    }
    visited[index] = true;
    let process = unique[index];
    let child_count = children.get(&process.pid).map_or(0, Vec::len);
    rows.push(ProcessTreeRow {
        pid: process.pid,
        depth,
        child_count,
    });
    if collapsed.contains(&process.pid) {
        // Hide the whole subtree from this view, and remember it as visited so
        // a cycle fallback pass does not turn hidden children into new roots.
        if let Some(list) = children.get(&process.pid) {
            for &child in list {
                mark_visited(child, unique, children, visited);
            }
        }
        return;
    }
    if let Some(list) = children.get(&process.pid) {
        for &child in list {
            visit_tree(child, depth + 1, unique, children, collapsed, visited, rows);
        }
    }
}

fn mark_visited(
    index: usize,
    unique: &[&ProcessInfo],
    children: &HashMap<u32, Vec<usize>>,
    visited: &mut [bool],
) {
    if visited[index] {
        return;
    }
    visited[index] = true;
    if let Some(list) = children.get(&unique[index].pid) {
        for &child in list {
            mark_visited(child, unique, children, visited);
        }
    }
}

/// Build a parent-before-child process tree. Siblings use `compare`. Missing
/// parents and self-parented processes become roots. Cycles are broken safely:
/// any process not reached from a root starts its own tree. Collapsed rows hide
/// their descendants. Each PID appears at most once.
pub fn build_process_tree<F>(
    processes: &[ProcessInfo],
    collapsed: &HashSet<u32>,
    mut compare: F,
) -> Vec<ProcessTreeRow>
where
    F: FnMut(&ProcessInfo, &ProcessInfo) -> Ordering,
{
    let mut unique: Vec<&ProcessInfo> = Vec::new();
    let mut by_pid: HashMap<u32, usize> = HashMap::new();
    for process in processes {
        if by_pid.contains_key(&process.pid) {
            continue;
        }
        by_pid.insert(process.pid, unique.len());
        unique.push(process);
    }
    let mut children: HashMap<u32, Vec<usize>> = HashMap::new();
    for (index, process) in unique.iter().enumerate() {
        if process.parent_pid == process.pid {
            continue;
        }
        if let Some(&parent_index) = by_pid.get(&process.parent_pid) {
            children
                .entry(unique[parent_index].pid)
                .or_default()
                .push(index);
        }
    }
    for list in children.values_mut() {
        list.sort_by(|&left, &right| {
            compare(unique[left], unique[right])
                .then_with(|| unique[left].pid.cmp(&unique[right].pid))
        });
    }
    let mut roots: Vec<usize> = unique
        .iter()
        .enumerate()
        .filter(|(_, process)| {
            process.parent_pid == process.pid || !by_pid.contains_key(&process.parent_pid)
        })
        .map(|(index, _)| index)
        .collect();
    roots.sort_by(|&left, &right| {
        compare(unique[left], unique[right])
            .then_with(|| unique[left].pid.cmp(&unique[right].pid))
    });
    let mut visited = vec![false; unique.len()];
    let mut rows = Vec::with_capacity(unique.len());
    for index in roots {
        visit_tree(
            index,
            0,
            &unique,
            &children,
            collapsed,
            &mut visited,
            &mut rows,
        );
    }
    // Leftover components are cycles. Start each with its sorted first process.
    loop {
        let remaining: Vec<usize> = unique
            .iter()
            .enumerate()
            .filter(|(index, _)| !visited[*index])
            .map(|(index, _)| index)
            .collect();
        if remaining.is_empty() {
            break;
        }
        let mut start = remaining[0];
        for &index in &remaining[1..] {
            let ordering = compare(unique[index], unique[start])
                .then_with(|| unique[index].pid.cmp(&unique[start].pid));
            if ordering == Ordering::Less {
                start = index;
            }
        }
        visit_tree(
            start,
            0,
            &unique,
            &children,
            collapsed,
            &mut visited,
            &mut rows,
        );
    }
    rows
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

    fn proc(pid: u32, parent_pid: u32, name: &str) -> ProcessInfo {
        ProcessInfo {
            pid,
            parent_pid,
            name: name.to_string(),
            path: None,
            hash: HashState::Pending,
        }
    }

    #[test]
    fn builds_process_tree_with_orphans_and_sibling_order() {
        let processes = vec![
            proc(10, 1, "explorer.exe"),
            proc(30, 10, "child-b.exe"),
            proc(20, 10, "child-a.exe"),
            proc(40, 20, "grandchild.exe"),
            proc(1, 9999, "root.exe"),
            proc(99, 4242, "orphan.exe"),
            proc(0, 0, "System Idle Process"),
        ];
        let rows = build_process_tree(&processes, &HashSet::new(), |a, b| {
            a.name.to_lowercase().cmp(&b.name.to_lowercase())
        });
        let pids: Vec<u32> = rows.iter().map(|row| row.pid).collect();
        assert!(pids.contains(&10) && pids.contains(&30) && pids.contains(&99));
        assert_eq!(rows.len(), 7);
        let row = |pid: u32| *rows.iter().find(|row| row.pid == pid).expect("row");
        assert_eq!(row(1).depth, 0);
        assert_eq!(row(10).depth, 1);
        assert_eq!(row(10).child_count, 2);
        assert_eq!(row(20).depth, 2);
        assert_eq!(row(40).depth, 3);
        assert_eq!(row(99).depth, 0);
        assert_eq!(row(0).depth, 0);
        let pos = |pid: u32| pids.iter().position(|value| *value == pid).expect("pid");
        assert!(pos(1) < pos(10));
        assert!(pos(20) < pos(30), "siblings sort by name");
        assert!(pos(20) < pos(40));

        let collapsed: HashSet<u32> = [10].into_iter().collect();
        let rows = build_process_tree(&processes, &collapsed, |a, b| a.pid.cmp(&b.pid));
        let pids: Vec<u32> = rows.iter().map(|row| row.pid).collect();
        assert!(pids.contains(&10));
        assert!(!pids.contains(&20));
        assert!(!pids.contains(&30));
        assert!(!pids.contains(&40));
        let node = rows.iter().find(|row| row.pid == 10).expect("node");
        assert_eq!(node.child_count, 2);
    }

    #[test]
    fn process_tree_handles_cycles_and_duplicate_pids() {
        let processes = vec![
            proc(1, 2, "b.exe"),
            proc(2, 1, "a.exe"),
            proc(2, 1, "a-duplicate.exe"),
            proc(3, 1, "leaf.exe"),
            proc(4, 4, "self.exe"),
        ];
        let rows = build_process_tree(&processes, &HashSet::new(), |a, b| a.pid.cmp(&b.pid));
        let pids: Vec<u32> = rows.iter().map(|row| row.pid).collect();
        assert_eq!(pids.len(), 4);
        let mut sorted = pids.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, vec![1, 2, 3, 4]);
        assert_eq!(rows.iter().filter(|row| row.pid == 2).count(), 1);
        assert!(rows.iter().all(|row| row.depth <= 3));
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
    fn computes_live_resource_percentages() {
        // One full CPU second spread over 10 seconds on 4 logical CPUs is 2.5%.
        assert!((cpu_percent(10_000_000, 10.0, 4) - 2.5).abs() < 0.001);
        assert_eq!(cpu_percent(10_000_000, 0.0, 4), 0.0);
        assert_eq!(cpu_percent(10_000_000, 10.0, 0), 0.0);
        assert_eq!(cpu_percent(u64::MAX, 0.001, 1), 100.0);

        assert!((memory_percent(512, 4096) - 12.5).abs() < 0.001);
        assert_eq!(memory_percent(512, 0), 0.0);
        assert_eq!(memory_percent(u64::MAX, 1), 100.0);

        assert!((bytes_per_sec(2048, 2.0) - 1024.0).abs() < 0.001);
        assert_eq!(bytes_per_sec(2048, 0.0), 0.0);
    }

    #[test]
    fn formats_io_rates() {
        assert_eq!(format_io_rate(0.0), "0 B/s");
        assert_eq!(format_io_rate(f64::NAN), "0 B/s");
        assert_eq!(format_io_rate(512.0), "512 B/s");
        assert_eq!(format_io_rate(1536.0), "1.5 KB/s");
        assert_eq!(format_io_rate(2.5 * 1024.0 * 1024.0), "2.5 MB/s");
        assert_eq!(format_io_rate(3.0 * 1024.0 * 1024.0 * 1024.0), "3.0 GB/s");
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

    #[cfg(windows)]
    fn spawn_ping() -> std::process::Child {
        use std::os::windows::process::CommandExt;
        use std::process::{Command, Stdio};
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        Command::new("ping")
            .args(["-n", "30", "127.0.0.1"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .expect("spawn ping child")
    }

    #[cfg(windows)]
    #[test]
    fn terminate_processes_ends_matching_targets_only() {
        let mut child = spawn_ping();
        let pid = child.id();
        let real_path = process_image_path(pid);
        assert!(real_path.is_some(), "spawned child path must be readable");

        // A target with another executable path must not end the PID.
        let wrong = terminate_processes(&[ProcessTarget {
            pid,
            name: "ping.exe".into(),
            path: Some(PathBuf::from(r"C:\Windows\System32\notepad.exe")),
        }]);
        assert!(wrong.ended.is_empty());
        assert_eq!(wrong.failed.len(), 1);
        assert!(wrong.failed[0].1.contains("different process"));
        assert!(child.try_wait().expect("check child").is_none());

        // A name-only target with another name must not end the PID.
        let wrong_name = terminate_processes(&[ProcessTarget {
            pid,
            name: "notepad.exe".into(),
            path: None,
        }]);
        assert!(wrong_name.ended.is_empty());
        assert_eq!(wrong_name.failed.len(), 1);
        assert!(child.try_wait().expect("check child").is_none());

        // The confirmed executable path ends the child.
        let report = terminate_processes(&[ProcessTarget {
            pid,
            name: "ping.exe".into(),
            path: real_path,
        }]);
        assert_eq!(report.ended, vec![pid]);
        assert!(report.failed.is_empty());
        let status = child.wait().expect("wait for terminated child");
        assert!(!status.success(), "the child must not exit normally");
    }

    #[cfg(windows)]
    #[test]
    fn terminate_processes_ends_name_only_targets() {
        let mut child = spawn_ping();
        let pid = child.id();
        let report = terminate_processes(&[ProcessTarget {
            pid,
            name: "PING.EXE".into(),
            path: None,
        }]);
        assert_eq!(report.ended, vec![pid]);
        assert!(report.failed.is_empty());
        let _ = child.wait();
    }

    #[cfg(windows)]
    #[test]
    fn terminate_processes_skips_system_idle_and_missing_pids() {
        let zero = terminate_processes(&[ProcessTarget {
            pid: 0,
            name: "System Idle Process".into(),
            path: None,
        }]);
        assert!(zero.ended.is_empty());
        assert!(zero.already_gone.is_empty());
        assert_eq!(zero.failed.len(), 1);
        assert_eq!(zero.failed[0].0, 0);

        let missing = terminate_processes(&[ProcessTarget {
            pid: u32::MAX - 1,
            name: "missing.exe".into(),
            path: Some(PathBuf::from(r"C:\Windows\missing.exe")),
        }]);
        assert!(missing.ended.is_empty());
        assert!(missing.failed.is_empty());
        assert_eq!(missing.already_gone, vec![u32::MAX - 1]);
    }
}
