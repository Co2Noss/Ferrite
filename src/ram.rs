//! Memory status and working-set trimming for the RAM page.
//!
//! Trimming asks Windows to empty the working sets of processes the current
//! user can open. It never terminates processes or changes priorities.

use std::mem::size_of;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{CloseHandle, FALSE};
use windows::Win32::System::ProcessStatus::EmptyWorkingSet;
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_QUERY_INFORMATION, PROCESS_SET_QUOTA,
};

#[derive(Clone, Copy, Debug, Default)]
pub struct MemoryStatus {
    pub total_bytes: u64,
    pub available_bytes: u64,
    pub used_bytes: u64,
    pub used_percent: f32,
    pub available_percent: f32,
}

/// Read current physical memory use.
pub fn memory_status() -> Option<MemoryStatus> {
    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: `status` is a valid, correctly sized MEMORYSTATUSEX for the call.
    if unsafe { GlobalMemoryStatusEx(&mut status) }.is_err() || status.ullTotalPhys == 0 {
        return None;
    }
    let total = status.ullTotalPhys;
    let available = status.ullAvailPhys.min(total);
    let used = total.saturating_sub(available);
    Some(MemoryStatus {
        total_bytes: total,
        available_bytes: available,
        used_bytes: used,
        used_percent: (used as f64 / total as f64 * 100.0) as f32,
        available_percent: (available as f64 / total as f64 * 100.0) as f32,
    })
}

#[derive(Clone, Debug, Default)]
pub struct TrimResult {
    pub processes_trimmed: u32,
    pub available_before: u64,
    pub available_after: u64,
    pub freed_bytes: u64,
}

/// Ask Windows to empty the working sets of all processes the current user can
/// open. This frees cached pages from RAM without closing any program.
pub fn trim_working_sets(cancel: &AtomicBool) -> TrimResult {
    let before = memory_status();
    let mut processes_trimmed = 0u32;
    let pids: Vec<u32> = crate::processes::enumerate_processes()
        .map(|list| list.iter().map(|process| process.pid).collect())
        .unwrap_or_default();
    for pid in pids {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        // SAFETY: `pid` comes from the process list. Access is limited to
        // querying and trimming the working set. The handle is closed below.
        unsafe {
            let Ok(handle) = OpenProcess(
                PROCESS_QUERY_INFORMATION | PROCESS_SET_QUOTA,
                FALSE,
                pid,
            ) else {
                continue;
            };
            if EmptyWorkingSet(handle).is_ok() {
                processes_trimmed = processes_trimmed.saturating_add(1);
            }
            let _ = CloseHandle(handle);
        }
    }
    let after = memory_status();
    let available_before = before.map(|status| status.available_bytes).unwrap_or(0);
    let available_after = after.map(|status| status.available_bytes).unwrap_or(0);
    TrimResult {
        processes_trimmed,
        available_before,
        available_after,
        freed_bytes: available_after.saturating_sub(available_before),
    }
}
