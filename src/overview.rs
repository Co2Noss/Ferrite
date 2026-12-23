//! Background telemetry, junk measurement, and honest badge helpers for the
//! Overview page.
//!
//! Pure calculations and parsers stay host-tested. Windows probes (CPU times,
//! WMI queries, free disk space, and drive health) run only on background
//! threads started by the UI. Missing or denied data returns `None` so the
//! page can show an explicit unknown or not-run state instead of a guess.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use crate::cleaner::{self, CleanCategory, ScanResult};
use crate::virustotal::VirusTotalStatus;

/// Default number of CPU samples kept for the Overview sparkline.
pub const CPU_HISTORY_LIMIT: usize = 48;

/// Raw CPU time counters from `GetSystemTimes` (100 ns units).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CpuCounters {
    pub idle: u64,
    pub kernel: u64,
    pub user: u64,
}

/// CPU usage from two counter snapshots. `kernel` includes idle time.
pub fn cpu_usage_from_counters(previous: CpuCounters, current: CpuCounters) -> Option<f32> {
    let idle_delta = current.idle.saturating_sub(previous.idle);
    let kernel_delta = current.kernel.saturating_sub(previous.kernel);
    let user_delta = current.user.saturating_sub(previous.user);
    let total_delta = kernel_delta.saturating_add(user_delta);
    if total_delta == 0 {
        return None;
    }
    let busy = total_delta.saturating_sub(idle_delta) as f64;
    Some(((busy / total_delta as f64) * 100.0).clamp(0.0, 100.0) as f32)
}

/// Convert a Windows thermal-zone reading in tenths of a Kelvin to Celsius.
pub fn kelvin_tenths_to_celsius(raw: u32) -> Option<i32> {
    if raw == 0 {
        return None;
    }
    let celsius = (raw as f64 / 10.0) - 273.15;
    if !(celsius.is_finite() && (-20.0..=150.0).contains(&celsius)) {
        return None;
    }
    Some(celsius.round() as i32)
}

/// Map one SMBIOS memory type code to a short DDR label.
pub fn memory_type_label(smbios_type: u32) -> Option<&'static str> {
    match smbios_type {
        20 => Some("DDR"),
        21 => Some("DDR2"),
        22 => Some("DDR2 FB-DIMM"),
        24 => Some("DDR3"),
        26 => Some("DDR4"),
        27 => Some("LPDDR"),
        28 => Some("LPDDR2"),
        29 => Some("LPDDR3"),
        30 => Some("LPDDR4"),
        34 => Some("DDR5"),
        35 => Some("LPDDR5"),
        _ => None,
    }
}

/// RAM details collected from `Win32_PhysicalMemory`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MemoryHardware {
    pub kind: Option<String>,
    pub speed_mts: Option<u32>,
    pub module_count: Option<u32>,
}

/// Summarize `(SMBIOSMemoryType, ConfiguredClockSpeed, Speed)` module tuples.
/// Type is shown only when every reported module agrees; speed prefers the
/// configured clock and falls back to the rated speed.
pub fn summarize_memory_modules(modules: &[(u32, u32, u32)]) -> MemoryHardware {
    if modules.is_empty() {
        return MemoryHardware::default();
    }
    let mut kind: Option<&'static str> = None;
    let mut mixed = false;
    for (smbios_type, _, _) in modules {
        if *smbios_type == 0 {
            continue;
        }
        let Some(label) = memory_type_label(*smbios_type) else {
            continue;
        };
        match kind {
            None => kind = Some(label),
            Some(existing) if existing != label => mixed = true,
            Some(_) => {}
        }
    }
    let configured = modules
        .iter()
        .map(|(_, configured, _)| *configured)
        .filter(|speed| *speed > 0)
        .max();
    let rated = modules
        .iter()
        .map(|(_, _, speed)| *speed)
        .filter(|speed| *speed > 0)
        .max();
    MemoryHardware {
        kind: if mixed {
            None
        } else {
            kind.map(str::to_string)
        },
        speed_mts: configured.or(rated),
        module_count: u32::try_from(modules.len()).ok(),
    }
}

/// Live CPU readings for the Overview KPI card.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CpuStats {
    pub usage_percent: Option<f32>,
    pub ghz: Option<f32>,
    pub temperature_c: Option<i32>,
    pub logical_threads: Option<u32>,
}

/// Live memory readings for the Overview KPI card.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RamStats {
    pub used_bytes: u64,
    pub total_bytes: u64,
    pub used_percent: f32,
    pub kind: Option<String>,
    pub speed_mts: Option<u32>,
    pub module_count: Option<u32>,
}

/// Free-space readings for the Windows system drive.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StorageStats {
    pub drive_letter: String,
    pub total_bytes: u64,
    pub free_bytes: u64,
}

impl StorageStats {
    pub fn used_bytes(&self) -> u64 {
        self.total_bytes.saturating_sub(self.free_bytes)
    }

    pub fn free_percent(&self) -> Option<f32> {
        if self.total_bytes == 0 {
            return None;
        }
        Some((self.free_bytes as f64 / self.total_bytes as f64 * 100.0).clamp(0.0, 100.0) as f32)
    }

    pub fn used_fraction(&self) -> Option<f32> {
        self.free_percent().map(|free| ((100.0 - free) / 100.0).clamp(0.0, 1.0))
    }
}

/// Drive health reported by Windows/S.M.A.R.T. for the system disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriveHealth {
    Good,
    Caution,
    Bad,
    Unknown,
}

impl DriveHealth {
    pub fn label(self) -> &'static str {
        match self {
            DriveHealth::Good => "Good",
            DriveHealth::Caution => "Caution",
            DriveHealth::Bad => "Bad",
            DriveHealth::Unknown => "Unknown",
        }
    }

    pub fn score(self) -> Option<u8> {
        match self {
            DriveHealth::Good => Some(100),
            DriveHealth::Caution => Some(65),
            DriveHealth::Bad => Some(30),
            DriveHealth::Unknown => None,
        }
    }
}

/// One live telemetry sample from the background Overview worker.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OverviewSample {
    pub cpu: CpuStats,
    pub ram: RamStats,
    pub storage: StorageStats,
}

/// Measured cleanup sizes for the Disk clutter card.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JunkScan {
    pub temp_bytes: u64,
    pub shader_bytes: u64,
    pub log_cache_bytes: u64,
    pub skipped: u64,
    pub errors: usize,
    pub admin_cache_skipped: bool,
    pub scanned: bool,
}

impl JunkScan {
    pub fn total_bytes(&self) -> u64 {
        self.temp_bytes
            .saturating_add(self.shader_bytes)
            .saturating_add(self.log_cache_bytes)
    }
}

/// Combine optional cleaner category scans into the three Overview segments.
pub fn junk_from_category_scans(
    user_temp: Option<&ScanResult>,
    windows_temp: Option<&ScanResult>,
    shader: Option<&ScanResult>,
    windows_update: Option<&ScanResult>,
    prefetch: Option<&ScanResult>,
    admin_cache_skipped: bool,
) -> JunkScan {
    let mut scan = JunkScan {
        admin_cache_skipped,
        scanned: user_temp.is_some() || shader.is_some() || windows_temp.is_some(),
        ..JunkScan::default()
    };
    let mut add = |result: Option<&ScanResult>, to_temp: bool, to_shader: bool, to_logs: bool| {
        let Some(result) = result else {
            return;
        };
        if to_temp {
            scan.temp_bytes = scan.temp_bytes.saturating_add(result.bytes);
        }
        if to_shader {
            scan.shader_bytes = scan.shader_bytes.saturating_add(result.bytes);
        }
        if to_logs {
            scan.log_cache_bytes = scan.log_cache_bytes.saturating_add(result.bytes);
        }
        scan.skipped = scan.skipped.saturating_add(result.skipped);
        scan.errors = scan.errors.saturating_add(result.errors.len());
    };
    add(user_temp, true, false, false);
    add(windows_temp, true, false, false);
    add(shader, false, true, false);
    add(windows_update, false, false, true);
    add(prefetch, false, false, true);
    scan
}

/// Junk totals plus the system drive's health from the same background scan.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JunkReport {
    pub junk: JunkScan,
    pub drive_health: Option<DriveHealth>,
}

/// Integrity result from a real repair scan in this session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntegrityOutcome {
    Passed,
    NeedsAttention,
    Failed,
}

impl IntegrityOutcome {
    pub fn score(self) -> u8 {
        match self {
            IntegrityOutcome::Passed => 100,
            IntegrityOutcome::NeedsAttention => 70,
            IntegrityOutcome::Failed => 35,
        }
    }
}

/// Overall system health rating derived from real scan and drive signals.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemHealthRating {
    Healthy,
    NeedsAttention,
    AtRisk,
}

impl SystemHealthRating {
    pub fn label(self) -> &'static str {
        match self {
            SystemHealthRating::Healthy => "Healthy",
            SystemHealthRating::NeedsAttention => "Needs attention",
            SystemHealthRating::AtRisk => "At risk",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SystemHealth {
    pub percent: u8,
    pub rating: SystemHealthRating,
}

/// Compute a health ring score. Returns `None` until at least one integrity
/// scan has a real result, so the ring shows "Not run" instead of a fake score.
/// Drive health, when known, adds one lighter-weight signal.
pub fn system_health(
    integrity: &[IntegrityOutcome],
    drive_health: Option<DriveHealth>,
) -> Option<SystemHealth> {
    if integrity.is_empty() {
        return None;
    }
    let mut weighted = 0u32;
    let mut weight = 0u32;
    for outcome in integrity {
        weighted += u32::from(outcome.score()) * 2;
        weight += 2;
    }
    if let Some(score) = drive_health.and_then(DriveHealth::score) {
        weighted += u32::from(score);
        weight += 1;
    }
    if weight == 0 {
        return None;
    }
    let percent = ((weighted as f64 / weight as f64).round() as u32).min(100) as u8;
    let rating = if integrity.contains(&IntegrityOutcome::Failed) {
        SystemHealthRating::AtRisk
    } else if integrity.contains(&IntegrityOutcome::NeedsAttention)
        || matches!(drive_health, Some(DriveHealth::Caution))
    {
        SystemHealthRating::NeedsAttention
    } else if percent >= 85 {
        SystemHealthRating::Healthy
    } else if percent >= 60 {
        SystemHealthRating::NeedsAttention
    } else {
        SystemHealthRating::AtRisk
    };
    Some(SystemHealth { percent, rating })
}

/// Honest VirusTotal status text for the Overview process table.
pub fn vt_status_label(
    key_present: bool,
    status: Option<VirusTotalStatus>,
    detections: u32,
    engines_total: u32,
) -> String {
    let Some(status) = status else {
        return if key_present {
            "Not checked".to_string()
        } else {
            "No API key".to_string()
        };
    };
    match status {
        VirusTotalStatus::Clean => format!("Clean ({detections}/{engines_total})"),
        VirusTotalStatus::Flagged => format!("Flagged ({detections}/{engines_total})"),
        VirusTotalStatus::NotFound => "Not found".to_string(),
        VirusTotalStatus::RateLimited => "Rate limited".to_string(),
        VirusTotalStatus::MissingApiKey => "No API key".to_string(),
        VirusTotalStatus::InvalidApiKey => "Invalid API key".to_string(),
        VirusTotalStatus::Forbidden => "Access denied".to_string(),
        VirusTotalStatus::ServerError => "Server error".to_string(),
        VirusTotalStatus::NetworkError => "Network error".to_string(),
        VirusTotalStatus::InvalidResponse => "Bad response".to_string(),
    }
}

/// Scan the built-in cleanup locations for the Disk clutter card and read the
/// system drive's health. Runs on a background thread.
pub fn scan_junk_report(is_admin: bool) -> JunkReport {
    let user_temp = cleaner::scan_category(CleanCategory::UserTemp);
    let shader = cleaner::scan_category(CleanCategory::ShaderCache);
    let windows_temp = if is_admin {
        Some(cleaner::scan_category(CleanCategory::WindowsTemp))
    } else {
        None
    };
    let windows_update = if is_admin {
        Some(cleaner::scan_category(CleanCategory::WindowsUpdateCache))
    } else {
        None
    };
    let prefetch = if is_admin {
        Some(cleaner::scan_category(CleanCategory::Prefetch))
    } else {
        None
    };
    let junk = junk_from_category_scans(
        Some(&user_temp),
        windows_temp.as_ref(),
        Some(&shader),
        windows_update.as_ref(),
        prefetch.as_ref(),
        !is_admin,
    );
    JunkReport {
        junk,
        drive_health: read_system_drive_health(),
    }
}

#[cfg(not(windows))]
fn read_system_drive_health() -> Option<DriveHealth> {
    None
}

/// Keep sampling CPU, memory, and system-drive free space in the background
/// until `stop` is set or the UI drops the receiver.
pub fn run_telemetry_loop(tx: Sender<OverviewSample>, stop: Arc<AtomicBool>) {
    #[cfg(windows)]
    windows_impl::run_telemetry_loop(tx, stop);
    #[cfg(not(windows))]
    {
        let _ = (tx, stop);
    }
}

#[cfg(windows)]
fn read_system_drive_health() -> Option<DriveHealth> {
    let letter = windows_impl::system_drive_letter()?;
    let disks = crate::disk::scan_disks();
    if let Some(info) = disks
        .iter()
        .find(|disk| disk.drive_letters.iter().any(|item| item.eq_ignore_ascii_case(&letter)))
    {
        return Some(match info.health {
            crate::disk::HealthRating::Good => DriveHealth::Good,
            crate::disk::HealthRating::Caution => DriveHealth::Caution,
            crate::disk::HealthRating::Bad => DriveHealth::Bad,
            crate::disk::HealthRating::Unknown => DriveHealth::Unknown,
        });
    }
    if disks.is_empty() {
        None
    } else {
        Some(DriveHealth::Unknown)
    }
}

#[cfg(windows)]
mod windows_impl {
    use super::*;

    use windows::core::PCWSTR;
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    use windows::Win32::System::Threading::GetSystemTimes;
    use windows::Win32::UI::Shell::FOLDERID_Windows;

    use crate::wmiutil;

    #[derive(Clone, Debug, Default)]
    struct StaticInfo {
        cpu_ghz: Option<f32>,
        logical_threads: Option<u32>,
        memory: MemoryHardware,
        drive_letter: String,
    }

    fn filetime_u64(time: FILETIME) -> u64 {
        (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)
    }

    fn read_cpu_counters() -> Option<CpuCounters> {
        let mut idle = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        // SAFETY: all three pointers point at valid FILETIME values for this
        // thread, and the call only writes to them.
        unsafe {
            GetSystemTimes(
                Some(&mut idle as *mut FILETIME),
                Some(&mut kernel as *mut FILETIME),
                Some(&mut user as *mut FILETIME),
            )
            .ok()?;
        }
        Some(CpuCounters {
            idle: filetime_u64(idle),
            kernel: filetime_u64(kernel),
            user: filetime_u64(user),
        })
    }

    pub(super) fn system_drive_letter() -> Option<String> {
        let windows_dir = crate::winutil::known_folder(&FOLDERID_Windows)?;
        let letter = windows_dir.to_string_lossy().chars().next()?;
        if !letter.is_ascii_alphabetic() {
            return None;
        }
        Some(format!("{}:", letter.to_ascii_uppercase()))
    }

    fn probe_static(services: Option<&windows::Win32::System::Wmi::IWbemServices>) -> StaticInfo {
        let threads = std::thread::available_parallelism()
            .ok()
            .and_then(|count| u32::try_from(count.get()).ok());
        let mut info = StaticInfo {
            logical_threads: threads,
            drive_letter: system_drive_letter().unwrap_or_else(|| "C:".to_string()),
            ..StaticInfo::default()
        };
        if let Some(services) = services {
            if let Ok(processors) = wmiutil::query_objects(
                services,
                "SELECT CurrentClockSpeed, NumberOfLogicalProcessors FROM Win32_Processor",
                8,
                wmiutil::QUERY_TIMEOUT,
            ) {
                if let Some(cpu) = processors.first() {
                    let mhz = wmiutil::u32_value(cpu, "CurrentClockSpeed").unwrap_or(0);
                    if mhz > 0 {
                        info.cpu_ghz = Some(mhz as f32 / 1000.0);
                    }
                    if let Some(logical) = wmiutil::u32_value(cpu, "NumberOfLogicalProcessors") {
                        if logical > 0 {
                            info.logical_threads = Some(logical);
                        }
                    }
                }
            }
            if let Ok(modules) = wmiutil::query_objects(
                services,
                "SELECT SMBIOSMemoryType, ConfiguredClockSpeed, Speed FROM Win32_PhysicalMemory",
                64,
                wmiutil::QUERY_TIMEOUT,
            ) {
                let parsed: Vec<(u32, u32, u32)> = modules
                    .iter()
                    .map(|module| {
                        (
                            wmiutil::u32_value(module, "SMBIOSMemoryType").unwrap_or(0),
                            wmiutil::u32_value(module, "ConfiguredClockSpeed").unwrap_or(0),
                            wmiutil::u32_value(module, "Speed").unwrap_or(0),
                        )
                    })
                    .collect();
                info.memory = summarize_memory_modules(&parsed);
            }
        }
        info
    }

    fn read_cpu_temperature(
        services: Option<&windows::Win32::System::Wmi::IWbemServices>,
    ) -> Option<i32> {
        let services = services?;
        let zones = wmiutil::query_objects(
            services,
            "SELECT CurrentTemperature FROM MSAcpi_ThermalZoneTemperature",
            8,
            Duration::from_secs(2),
        )
        .ok()?;
        zones
            .iter()
            .filter_map(|zone| wmiutil::u32_value(zone, "CurrentTemperature"))
            .find_map(kelvin_tenths_to_celsius)
    }

    fn read_storage(drive_letter: &str) -> StorageStats {
        let mut storage = StorageStats {
            drive_letter: drive_letter.to_string(),
            ..StorageStats::default()
        };
        let root = format!("{drive_letter}\\");
        let wide: Vec<u16> = root.encode_utf16().chain(std::iter::once(0)).collect();
        let mut free = 0u64;
        let mut total = 0u64;
        let mut total_free = 0u64;
        // SAFETY: `wide` is null-terminated UTF-16 for this call, and the three
        // output pointers point at local u64 values.
        let ok = unsafe {
            GetDiskFreeSpaceExW(
                PCWSTR(wide.as_ptr()),
                Some(&mut free as *mut u64),
                Some(&mut total as *mut u64),
                Some(&mut total_free as *mut u64),
            )
        }
        .is_ok();
        if ok {
            storage.total_bytes = total;
            storage.free_bytes = free.min(total);
        }
        storage
    }

    fn build_sample(
        static_info: &StaticInfo,
        usage_percent: Option<f32>,
        temperature_c: Option<i32>,
    ) -> OverviewSample {
        let memory = crate::ram::memory_status();
        let mut ram = RamStats {
            kind: static_info.memory.kind.clone(),
            speed_mts: static_info.memory.speed_mts,
            module_count: static_info.memory.module_count,
            ..RamStats::default()
        };
        if let Some(status) = memory {
            ram.used_bytes = status.used_bytes;
            ram.total_bytes = status.total_bytes;
            ram.used_percent = status.used_percent;
        }
        OverviewSample {
            cpu: CpuStats {
                usage_percent,
                ghz: static_info.cpu_ghz,
                temperature_c,
                logical_threads: static_info.logical_threads,
            },
            ram,
            storage: read_storage(&static_info.drive_letter),
        }
    }

    pub(super) fn run_telemetry_loop(tx: Sender<OverviewSample>, stop: Arc<AtomicBool>) {
        let _com = wmiutil::init_com();
        let cim = wmiutil::connect_wmi(r"ROOT\CIMV2");
        let thermal = wmiutil::connect_wmi(r"ROOT\WMI");
        let static_info = probe_static(cim.as_ref());
        let mut previous = read_cpu_counters();
        let mut temperature = None;
        let mut tick = 0u32;
        loop {
            thread::sleep(Duration::from_millis(if tick == 0 { 600 } else { 1000 }));
            if stop.load(Ordering::Relaxed) {
                return;
            }
            let current = read_cpu_counters();
            let usage = match (previous, current) {
                (Some(before), Some(after)) => cpu_usage_from_counters(before, after),
                _ => None,
            };
            if current.is_some() {
                previous = current;
            }
            if tick % 5 == 0 {
                temperature = read_cpu_temperature(thermal.as_ref());
            }
            let sample = build_sample(&static_info, usage, temperature);
            if tx.send(sample).is_err() {
                return;
            }
            tick = tick.saturating_add(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scan(bytes: u64, skipped: u64, errors: usize) -> ScanResult {
        ScanResult {
            bytes,
            skipped,
            errors: vec!["sample".to_string(); errors],
            ..ScanResult::default()
        }
    }

    #[test]
    fn cpu_usage_uses_idle_delta_over_total_delta() {
        let previous = CpuCounters {
            idle: 100,
            kernel: 200,
            user: 100,
        };
        let half = CpuCounters {
            idle: 150,
            kernel: 275,
            user: 125,
        };
        let usage = cpu_usage_from_counters(previous, half).unwrap();
        assert!((usage - 50.0).abs() < 0.01);

        let idle = CpuCounters {
            idle: 200,
            kernel: 300,
            user: 100,
        };
        assert_eq!(cpu_usage_from_counters(previous, idle), Some(0.0));

        let busy = CpuCounters {
            idle: 100,
            kernel: 300,
            user: 100,
        };
        assert_eq!(cpu_usage_from_counters(previous, busy), Some(100.0));
        assert_eq!(cpu_usage_from_counters(previous, previous), None);
    }

    #[test]
    fn temperature_and_memory_labels_are_checked() {
        assert_eq!(kelvin_tenths_to_celsius(3100), Some(37));
        assert_eq!(kelvin_tenths_to_celsius(0), None);
        assert_eq!(kelvin_tenths_to_celsius(10), None);
        assert_eq!(memory_type_label(26), Some("DDR4"));
        assert_eq!(memory_type_label(34), Some("DDR5"));
        assert_eq!(memory_type_label(31), None);
    }

    #[test]
    fn memory_modules_prefer_configured_speed_and_agree_on_type() {
        let summary = summarize_memory_modules(&[(34, 5600, 5600), (34, 5600, 5600)]);
        assert_eq!(summary.kind.as_deref(), Some("DDR5"));
        assert_eq!(summary.speed_mts, Some(5600));
        assert_eq!(summary.module_count, Some(2));

        let fallback = summarize_memory_modules(&[(0, 0, 3200), (0, 0, 3000)]);
        assert_eq!(fallback.kind, None);
        assert_eq!(fallback.speed_mts, Some(3200));

        let mixed = summarize_memory_modules(&[(26, 3200, 3200), (34, 4800, 4800)]);
        assert_eq!(mixed.kind, None);
        assert_eq!(mixed.speed_mts, Some(4800));

        assert_eq!(summarize_memory_modules(&[]), MemoryHardware::default());
    }

    #[test]
    fn storage_free_percent_and_used_fraction_handle_empty_values() {
        let storage = StorageStats {
            drive_letter: "C:".to_string(),
            total_bytes: 1000,
            free_bytes: 760,
        };
        assert_eq!(storage.used_bytes(), 240);
        assert!((storage.free_percent().unwrap() - 76.0).abs() < 0.01);
        assert!((storage.used_fraction().unwrap() - 0.24).abs() < 0.01);
        let empty = StorageStats::default();
        assert_eq!(empty.free_percent(), None);
        assert_eq!(empty.used_fraction(), None);
    }

    #[test]
    fn junk_scan_groups_temp_shader_and_log_cache_bytes() {
        let user = scan(100, 1, 1);
        let win_temp = scan(50, 2, 0);
        let shader = scan(300, 0, 0);
        let update = scan(400, 3, 0);
        let prefetch = scan(25, 0, 0);
        let junk = junk_from_category_scans(
            Some(&user),
            Some(&win_temp),
            Some(&shader),
            Some(&update),
            Some(&prefetch),
            false,
        );
        assert_eq!(junk.temp_bytes, 150);
        assert_eq!(junk.shader_bytes, 300);
        assert_eq!(junk.log_cache_bytes, 425);
        assert_eq!(junk.total_bytes(), 875);
        assert_eq!(junk.skipped, 6);
        assert_eq!(junk.errors, 1);
        assert!(junk.scanned);
        assert!(!junk.admin_cache_skipped);

        let standard = junk_from_category_scans(
            Some(&user),
            None,
            Some(&shader),
            None,
            None,
            true,
        );
        assert_eq!(standard.total_bytes(), 400);
        assert!(standard.admin_cache_skipped);
    }

    #[test]
    fn system_health_stays_unrun_without_integrity_results() {
        assert_eq!(system_health(&[], Some(DriveHealth::Good)), None);
        assert_eq!(system_health(&[], Some(DriveHealth::Bad)), None);

        let passed = system_health(&[IntegrityOutcome::Passed], Some(DriveHealth::Good)).unwrap();
        assert_eq!(passed.percent, 100);
        assert_eq!(passed.rating, SystemHealthRating::Healthy);

        let caution = system_health(&[IntegrityOutcome::Passed], Some(DriveHealth::Bad)).unwrap();
        assert_eq!(caution.percent, 77);
        assert_eq!(caution.rating, SystemHealthRating::NeedsAttention);

        let failed = system_health(&[IntegrityOutcome::Failed], None).unwrap();
        assert_eq!(failed.percent, 35);
        assert_eq!(failed.rating, SystemHealthRating::AtRisk);

        let unknown_drive = system_health(
            &[IntegrityOutcome::NeedsAttention],
            Some(DriveHealth::Unknown),
        )
        .unwrap();
        assert_eq!(unknown_drive.percent, 70);
        assert_eq!(unknown_drive.rating, SystemHealthRating::NeedsAttention);
    }

    #[test]
    fn system_health_rating_matches_the_worst_signal() {
        let mixed = system_health(
            &[IntegrityOutcome::Passed, IntegrityOutcome::NeedsAttention],
            Some(DriveHealth::Good),
        )
        .unwrap();
        assert_eq!(mixed.percent, 88);
        assert_eq!(mixed.rating, SystemHealthRating::NeedsAttention);

        let failed = system_health(
            &[IntegrityOutcome::Passed, IntegrityOutcome::Failed],
            Some(DriveHealth::Good),
        )
        .unwrap();
        assert_eq!(failed.percent, 74);
        assert_eq!(failed.rating, SystemHealthRating::AtRisk);

        let caution_drive = system_health(
            &[IntegrityOutcome::Passed],
            Some(DriveHealth::Caution),
        )
        .unwrap();
        assert_eq!(caution_drive.percent, 88);
        assert_eq!(caution_drive.rating, SystemHealthRating::NeedsAttention);
    }

    #[test]
    fn vt_status_labels_never_fake_a_clean_result() {
        assert_eq!(vt_status_label(false, None, 0, 0), "No API key");
        assert_eq!(vt_status_label(true, None, 0, 0), "Not checked");
        assert_eq!(
            vt_status_label(true, Some(VirusTotalStatus::Clean), 0, 74),
            "Clean (0/74)"
        );
        assert_eq!(
            vt_status_label(true, Some(VirusTotalStatus::Flagged), 3, 70),
            "Flagged (3/70)"
        );
        assert_eq!(
            vt_status_label(true, Some(VirusTotalStatus::RateLimited), 0, 0),
            "Rate limited"
        );
        assert_eq!(
            vt_status_label(true, Some(VirusTotalStatus::MissingApiKey), 0, 0),
            "No API key"
        );
        assert_eq!(
            vt_status_label(false, Some(VirusTotalStatus::Clean), 0, 74),
            "Clean (0/74)"
        );
    }

    #[test]
    fn drive_health_scores_map_to_expected_values() {
        assert_eq!(DriveHealth::Good.score(), Some(100));
        assert_eq!(DriveHealth::Caution.score(), Some(65));
        assert_eq!(DriveHealth::Bad.score(), Some(30));
        assert_eq!(DriveHealth::Unknown.score(), None);
        assert_eq!(DriveHealth::Good.label(), "Good");
    }
}
