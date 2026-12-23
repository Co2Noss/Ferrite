//! Read-only hardware readiness checks for the Hardware checks page.
//!
//! Everything in this module is read-only. Windows probes run PowerShell or
//! WMI synchronously on the calling thread, so the UI calls
//! [`scan_hardware_checks`] from a background worker. Each probe is bounded by
//! a timeout and a failed probe becomes an "Unable to verify" card instead of
//! blocking or failing the whole scan.

use std::collections::BTreeSet;

use serde_json::Value;

/// Windows Settings page for advanced display settings (refresh rate).
pub const DISPLAY_SETTINGS_ADVANCED_URL: &str = "ms-settings:display-advancedgraphics";
/// Fallback Windows Settings page when advanced display settings is missing.
pub const DISPLAY_SETTINGS_FALLBACK_URL: &str = "ms-settings:display";

/// Minimum size of a memory window that Ferrite treats as a Resizable BAR
/// allocation instead of the classic 256 MB BAR window.
const MIN_REBAR_BYTES: u64 = 512 * 1024 * 1024;
/// Addresses at or above 4 GiB need a 64-bit (large) BAR.
const ABOVE_4G: u64 = 0x1_0000_0000;
/// Typical lowest DDR4 JEDEC clock. Speeds below this while the rated speed is
/// at least this high usually mean the memory fell back to a safe default.
const JEDEC_DDR4_FLOOR_MHZ: u32 = 2133;

/// Badge shown on each audit card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HardwareBadge {
    Optimal,
    ActionRecommended,
    Info,
    UnableToVerify,
}

impl HardwareBadge {
    /// Short label used by the UI badge.
    pub fn label(self) -> &'static str {
        match self {
            HardwareBadge::Optimal => "Optimal",
            HardwareBadge::ActionRecommended => "Action Recommended",
            HardwareBadge::Info => "Info",
            HardwareBadge::UnableToVerify => "Unable to verify",
        }
    }
}

/// One read-only hardware audit card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HardwareCheck {
    pub id: String,
    pub title: String,
    pub badge: HardwareBadge,
    pub summary: String,
    pub detail: String,
    /// Expandable BIOS tip, currently used for Resizable BAR when it is off.
    pub tip: Option<String>,
    /// Optional Windows Settings URL for a follow-up action.
    pub action_url: Option<String>,
}

/// Run the four read-only checks. Always returns all four cards in a stable
/// order and never panics.
pub fn scan_hardware_checks() -> Vec<HardwareCheck> {
    #[cfg(windows)]
    {
        scan_windows()
    }
    #[cfg(not(windows))]
    {
        fallback_checks("Hardware checks are only available on Windows.")
    }
}

// ---------------------------------------------------------------------------
// Pure data helpers and parsers
// ---------------------------------------------------------------------------

fn as_u64(value: Option<&Value>) -> Option<u64> {
    match value? {
        Value::Number(number) => number
            .as_u64()
            .or_else(|| number.as_i64().filter(|value| *value >= 0).map(|v| v as u64)),
        Value::String(text) => {
            let trimmed = text.trim();
            if let Some(hex) = trimmed
                .strip_prefix("0x")
                .or_else(|| trimmed.strip_prefix("0X"))
            {
                u64::from_str_radix(hex, 16).ok()
            } else {
                trimmed.parse::<u64>().ok()
            }
        }
        _ => None,
    }
}

fn as_u32(value: Option<&Value>) -> Option<u32> {
    as_u64(value).and_then(|number| u32::try_from(number).ok())
}

fn as_bool(value: Option<&Value>) -> Option<bool> {
    match value? {
        Value::Bool(flag) => Some(*flag),
        Value::String(text) => match text.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" => Some(true),
            "false" | "0" | "no" => Some(false),
            _ => None,
        },
        Value::Number(number) => number.as_i64().map(|number| number != 0),
        _ => None,
    }
}

fn as_text(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.trim().to_string(),
        Some(Value::Number(number)) => number.to_string(),
        Some(Value::Bool(flag)) => flag.to_string(),
        _ => String::new(),
    }
}

fn optional_text(value: Option<&Value>) -> Option<String> {
    let text = as_text(value);
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

fn array_or_single(value: Option<&Value>) -> Vec<&Value> {
    match value {
        Some(Value::Array(items)) => items.iter().collect(),
        Some(Value::Object(_)) => value.into_iter().collect(),
        _ => Vec::new(),
    }
}

/// Strip a UTF-8 BOM and any PowerShell chatter around the JSON object.
fn json_payload(text: &str) -> Option<&str> {
    let trimmed = text.trim().trim_start_matches('\u{feff}').trim();
    let start = trimmed.find('{')?;
    let end = trimmed.rfind('}')?;
    if end < start {
        return None;
    }
    Some(&trimmed[start..=end])
}

fn parse_json_object(text: &str) -> Result<Value, String> {
    let payload = json_payload(text)
        .ok_or_else(|| "The Windows query did not return readable data.".to_string())?;
    let value: Value =
        serde_json::from_str(payload).map_err(|_| "The Windows query returned invalid data.".to_string())?;
    if value.is_object() {
        Ok(value)
    } else {
        Err("The Windows query returned an unexpected data shape.".to_string())
    }
}

fn clean_fragment(text: &str, limit: usize) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = collapsed.trim();
    if trimmed.chars().count() <= limit {
        trimmed.to_string()
    } else {
        let mut out: String = trimmed.chars().take(limit).collect();
        out.push('…');
        out
    }
}

// ---------------------------------------------------------------------------
// Resizable BAR (ReBAR / SAM)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GpuRangeKind {
    Mem,
    Large,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct GpuMemoryRange {
    kind: GpuRangeKind,
    start: u64,
    end: u64,
}

impl GpuMemoryRange {
    fn size(&self) -> u64 {
        self.end.saturating_sub(self.start).saturating_add(1)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct GpuInfo {
    name: String,
    pnp_id: String,
    adapter_ram: Option<u64>,
    ranges: Vec<GpuMemoryRange>,
}

fn parse_gpus(text: &str) -> Result<Vec<GpuInfo>, String> {
    let root = parse_json_object(text)?;
    if let Some(error) = optional_text(root.get("error")) {
        return Err(clean_fragment(&error, 180));
    }
    let gpus = array_or_single(root.get("gpus"))
        .into_iter()
        .filter_map(|item| {
            let name = as_text(item.get("name"));
            let pnp_id = as_text(item.get("pnp_id"));
            if name.is_empty() && pnp_id.is_empty() {
                return None;
            }
            let ranges = array_or_single(item.get("ranges"))
                .into_iter()
                .filter_map(|range| {
                    let start = as_u64(range.get("start"))?;
                    let end = as_u64(range.get("end"))?;
                    if end < start {
                        return None;
                    }
                    let kind = match as_text(range.get("kind")).to_ascii_lowercase().as_str() {
                        "large" | "memlarge" | "mem_large" => GpuRangeKind::Large,
                        _ => GpuRangeKind::Mem,
                    };
                    Some(GpuMemoryRange { kind, start, end })
                })
                .collect();
            Some(GpuInfo {
                name,
                pnp_id,
                adapter_ram: as_u64(item.get("adapter_ram")),
                ranges,
            })
        })
        .collect();
    Ok(gpus)
}

fn gpu_looks_virtual(gpu: &GpuInfo) -> bool {
    let haystack = format!("{} {}", gpu.name, gpu.pnp_id).to_ascii_lowercase();
    const VIRTUAL_MARKERS: &[&str] = &[
        "microsoft basic display",
        "microsoft basic render",
        "remote display",
        "virtual",
        "vmware",
        "vbox",
        "virtualbox",
        "hyper-v",
        "citrix",
        "parsec",
        "spacedesk",
        "iddsampledriver",
        "indirect display",
        "oray",
        "meta quest",
        "oculus",
        "qemu",
        "bochs",
        "dameware",
    ];
    VIRTUAL_MARKERS.iter().any(|marker| haystack.contains(marker))
}

/// Higher score means more likely to be the primary discrete GPU that games
/// use. Integrated graphics score below 50 and are not selected.
fn gpu_discrete_score(gpu: &GpuInfo) -> u32 {
    let pnp = gpu.pnp_id.to_ascii_uppercase();
    let name = gpu.name.to_ascii_lowercase();
    let is_pci = pnp.starts_with("PCI\\");
    if !is_pci {
        return 0;
    }
    if pnp.contains("VEN_10DE") {
        // NVIDIA GPUs exposed through PCI are discrete.
        100
    } else if pnp.contains("VEN_8086") {
        if name.contains("arc") {
            80
        } else {
            10
        }
    } else if pnp.contains("VEN_1002") || pnp.contains("VEN_1022") {
        if name.contains("rx ")
            || name.contains(" rx")
            || name.contains("radeon pro")
            || name.contains("firepro")
            || name.contains("radeon vii")
        {
            90
        } else {
            30
        }
    } else {
        20
    }
}

fn select_primary_discrete_gpu(gpus: &[GpuInfo]) -> Option<&GpuInfo> {
    gpus.iter()
        .filter(|gpu| !gpu_looks_virtual(gpu))
        .map(|gpu| (gpu_discrete_score(gpu), gpu.adapter_ram.unwrap_or(0), gpu))
        .filter(|(score, _, _)| *score >= 50)
        .max_by(|(score_a, ram_a, _), (score_b, ram_b, _)| {
            score_a.cmp(score_b).then(ram_a.cmp(ram_b))
        })
        .map(|(_, _, gpu)| gpu)
}

fn range_indicates_resizable_bar(range: &GpuMemoryRange) -> bool {
    let size = range.size();
    if size < MIN_REBAR_BYTES {
        return false;
    }
    range.kind == GpuRangeKind::Large || range.start >= ABOVE_4G
}

fn range_label(range: &GpuMemoryRange) -> String {
    let kind = match range.kind {
        GpuRangeKind::Large => "Large Memory Range",
        GpuRangeKind::Mem => "Memory Range",
    };
    format!(
        "{kind} 0x{:X}-0x{:X} ({})",
        range.start,
        range.end,
        crate::util::format_bytes(range.size())
    )
}

fn rebar_bios_tip() -> String {
    "In your motherboard BIOS/UEFI, enable Above 4G Decoding (also called 4G Decoding or 64-bit BAR) and Resizable BAR (AMD calls it Smart Access Memory / SAM). Use UEFI boot mode with CSM disabled, save, and exit. If the options are missing, update the motherboard BIOS and check that the graphics card supports Resizable BAR.".to_string()
}

fn evaluate_resizable_bar(gpus: &[GpuInfo]) -> (HardwareBadge, String, String, Option<String>) {
    let Some(gpu) = select_primary_discrete_gpu(gpus) else {
        return (
            HardwareBadge::UnableToVerify,
            "No discrete graphics card was identified, so Resizable BAR could not be checked."
                .to_string(),
            "Ferrite found only integrated, virtual, or basic display adapters. Resizable BAR / Smart Access Memory applies to discrete PCI Express graphics cards.".to_string(),
            None,
        );
    };
    let display_name = if gpu.name.is_empty() {
        "the primary discrete GPU".to_string()
    } else {
        gpu.name.clone()
    };
    if gpu.ranges.is_empty() {
        return (
            HardwareBadge::UnableToVerify,
            format!(
                "Windows did not report PCI memory resources for {display_name}, so Resizable BAR could not be verified."
            ),
            "Some drivers, virtual machines, or restricted accounts do not expose GPU resource allocations to Windows Management Instrumentation. Check Device Manager > Display adapters > Properties > Resources for a Large Memory Range entry.".to_string(),
            None,
        );
    }
    let best = gpu
        .ranges
        .iter()
        .filter(|range| range_indicates_resizable_bar(range))
        .max_by_key(|range| range.size());
    let large_range_mentioned = gpu
        .ranges
        .iter()
        .any(|range| range.kind == GpuRangeKind::Large);
    if let Some(range) = best {
        let detail = format!(
            "Primary discrete GPU: {display_name}. {} ({}) was assigned to the GPU. Resizable BAR lets the CPU access a much larger window of GPU memory at once; AMD calls its version Smart Access Memory (SAM).",
            range_label(range),
            if large_range_mentioned || range.start >= ABOVE_4G {
                "64-bit BAR above 4 GB"
            } else {
                "large BAR"
            }
        );
        return (
            HardwareBadge::Optimal,
            format!(
                "Resizable BAR appears to be enabled on {display_name}. Windows assigned a {} memory window to the GPU.",
                crate::util::format_bytes(range.size())
            ),
            detail,
            None,
        );
    }
    let ranges = gpu
        .ranges
        .iter()
        .take(6)
        .map(range_label)
        .collect::<Vec<_>>()
        .join("; ");
    let detail = format!(
        "Primary discrete GPU: {display_name}. Windows reported only standard memory ranges ({ranges}); no Large Memory Range or 64-bit BAR of at least 512 MB was found. Resizable BAR may be off in firmware, unsupported by the card, or unavailable on this platform."
    );
    (
        HardwareBadge::ActionRecommended,
        format!(
            "Resizable BAR does not appear to be enabled on {display_name}. Windows has not assigned a large memory range to the GPU."
        ),
        detail,
        Some(rebar_bios_tip()),
    )
}

// ---------------------------------------------------------------------------
// RAM speed (XMP / EXPO)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
struct RamModule {
    capacity_bytes: Option<u64>,
    rated_mhz: Option<u32>,
    configured_mhz: Option<u32>,
    locator: Option<String>,
}

fn parse_ram_modules(text: &str) -> Result<Vec<RamModule>, String> {
    let root = parse_json_object(text)?;
    if let Some(error) = optional_text(root.get("error")) {
        return Err(clean_fragment(&error, 180));
    }
    let modules: Vec<RamModule> = array_or_single(root.get("modules"))
        .into_iter()
        .map(|item| RamModule {
            capacity_bytes: as_u64(item.get("capacity")).filter(|value| *value > 0),
            rated_mhz: as_u32(item.get("speed")).filter(|value| *value > 0),
            configured_mhz: as_u32(item.get("configured")).filter(|value| *value > 0),
            locator: optional_text(item.get("locator")),
        })
        .collect();
    if modules.is_empty() {
        return Err("Windows did not report any physical memory modules.".to_string());
    }
    Ok(modules)
}

fn ram_module_line(index: usize, module: &RamModule) -> String {
    let slot = module
        .locator
        .clone()
        .filter(|locator| !locator.is_empty())
        .unwrap_or_else(|| format!("Module {}", index + 1));
    let capacity = module
        .capacity_bytes
        .map(crate::util::format_bytes)
        .unwrap_or_else(|| "capacity unknown".to_string());
    let rated = module
        .rated_mhz
        .map(|mhz| format!("{mhz} MHz rated"))
        .unwrap_or_else(|| "rated speed unknown".to_string());
    let configured = module
        .configured_mhz
        .map(|mhz| format!("{mhz} MHz running"))
        .unwrap_or_else(|| "running speed unknown".to_string());
    format!("{slot}: {capacity}, {rated}, {configured}")
}

fn evaluate_ram_speed(modules: &[RamModule]) -> (HardwareBadge, String, String) {
    if modules.is_empty() {
        return (
            HardwareBadge::UnableToVerify,
            "Ferrite could not read the installed memory modules.".to_string(),
            "Windows did not return memory data from Win32_PhysicalMemory.".to_string(),
        );
    }
    let lines = modules
        .iter()
        .enumerate()
        .map(|(index, module)| ram_module_line(index, module))
        .collect::<Vec<_>>()
        .join("; ");
    let configured: Vec<u32> = modules
        .iter()
        .filter_map(|module| module.configured_mhz)
        .collect();
    let rated: Vec<u32> = modules
        .iter()
        .filter_map(|module| module.rated_mhz)
        .collect();
    let configured_missing = configured.len() < modules.len();
    let rated_missing = rated.is_empty();

    let unique_configured: BTreeSet<u32> = configured.iter().copied().collect();
    let mismatched = unique_configured.len() > 1;

    let mut low_reasons: Vec<String> = Vec::new();
    for (index, module) in modules.iter().enumerate() {
        let (Some(rated_mhz), Some(configured_mhz)) = (module.rated_mhz, module.configured_mhz) else {
            continue;
        };
        let below_rated = u64::from(configured_mhz) * 100 < u64::from(rated_mhz) * 90;
        let below_jedec_floor =
            rated_mhz >= JEDEC_DDR4_FLOOR_MHZ && configured_mhz < JEDEC_DDR4_FLOOR_MHZ;
        if below_rated || below_jedec_floor {
            let slot = module
                .locator
                .clone()
                .unwrap_or_else(|| format!("Module {}", index + 1));
            low_reasons.push(format!(
                "{slot} runs at {configured_mhz} MHz but is rated for {rated_mhz} MHz"
            ));
        }
    }
    let below_rated = !low_reasons.is_empty();

    if configured.is_empty() {
        return (
            HardwareBadge::UnableToVerify,
            "Windows did not report the configured memory speed, so Ferrite could not confirm whether XMP or EXPO is active.".to_string(),
            format!("{lines}. The rated speed is shown, but ConfiguredClockSpeed was unavailable."),
        );
    }

    if mismatched || below_rated {
        let mut reasons: Vec<String> = Vec::new();
        if below_rated {
            reasons.push("Memory is running noticeably below its rated speed.".to_string());
        }
        if mismatched {
            let speeds = unique_configured
                .iter()
                .map(|speed| format!("{speed} MHz"))
                .collect::<Vec<_>>()
                .join(", ");
            reasons.push(format!("Installed sticks are running at different speeds ({speeds})."));
        }
        let summary = match (mismatched, below_rated) {
            (true, true) => "Your memory sticks are running at different speeds and below their rated speed. Check the memory profile in BIOS/UEFI."
                .to_string(),
            (true, false) => "Your memory sticks are running at different speeds. Check the memory profile in BIOS/UEFI."
                .to_string(),
            _ => "Your memory is running below its rated speed. Check that XMP or EXPO is enabled in BIOS/UEFI."
                .to_string(),
        };
        let mut detail = format!("{}. {}", lines, reasons.join(" "));
        if below_rated {
            detail.push_str(&format!(" Details: {}.", low_reasons.join("; ")));
        }
        detail.push_str(
            " XMP (Intel) and EXPO or DOCP (AMD) are the BIOS memory profiles that let RAM run at its advertised speed. If the profile is already on, the motherboard, CPU, or number of sticks may be limiting the clock.",
        );
        if configured_missing {
            detail.push_str(" Some modules did not report their configured speed.");
        }
        return (HardwareBadge::ActionRecommended, summary, detail);
    }

    if rated_missing {
        return (
            HardwareBadge::UnableToVerify,
            "Windows did not report the rated memory speed, so Ferrite could not compare it with the configured speed.".to_string(),
            format!("{lines}. ConfiguredClockSpeed was available, but Speed was not."),
        );
    }

    if modules.len() == 1 {
        return (
            HardwareBadge::Info,
            "Your single memory module is running at its rated speed. A matched pair of sticks enables dual-channel memory bandwidth."
                .to_string(),
            format!(
                "{lines}. XMP/EXPO is not needed for the reported speed, or it is already active. One module works normally, but two matched modules can help CPU-heavy games."
            ),
        );
    }

    (
        HardwareBadge::Optimal,
        "Your memory is running at its rated speed and all sticks match. XMP/EXPO is active or the rated speed is already the default."
            .to_string(),
        format!("{lines}. No action is needed."),
    )
}

// ---------------------------------------------------------------------------
// Monitor refresh rate
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
struct DisplayRefresh {
    name: String,
    current_hz: Option<u32>,
    max_hz: Option<u32>,
    width: Option<u32>,
    height: Option<u32>,
}

fn plausible_hz(value: Option<u32>) -> Option<u32> {
    value.filter(|hz| (2..=1000).contains(hz))
}

fn parse_displays(text: &str) -> Result<Vec<DisplayRefresh>, String> {
    let root = parse_json_object(text)?;
    let displays: Vec<DisplayRefresh> = array_or_single(root.get("displays"))
        .into_iter()
        .map(|item| DisplayRefresh {
            name: as_text(item.get("name")),
            current_hz: plausible_hz(as_u32(item.get("current"))),
            max_hz: plausible_hz(as_u32(item.get("max"))),
            width: as_u32(item.get("width")).filter(|value| *value > 0),
            height: as_u32(item.get("height")).filter(|value| *value > 0),
        })
        .filter(|display| display.current_hz.is_some() || display.max_hz.is_some())
        .collect();
    if displays.is_empty() {
        return Err("Windows did not report an active display refresh rate.".to_string());
    }
    Ok(displays)
}

fn display_name(display: &DisplayRefresh, index: usize) -> String {
    let name = display.name.trim();
    let cleaned = name.strip_prefix(r"\\.\").unwrap_or(name).trim();
    if cleaned.is_empty() {
        format!("Display {}", index + 1)
    } else {
        cleaned.to_string()
    }
}

fn display_status_line(display: &DisplayRefresh, index: usize) -> String {
    let name = display_name(display, index);
    let current = display
        .current_hz
        .map(|hz| format!("{hz} Hz now"))
        .unwrap_or_else(|| "current refresh rate unknown".to_string());
    let max = display
        .max_hz
        .map(|hz| format!("up to {hz} Hz supported"))
        .unwrap_or_else(|| "maximum refresh rate unknown".to_string());
    let resolution = match (display.width, display.height) {
        (Some(width), Some(height)) => format!(", {width}x{height}"),
        _ => String::new(),
    };
    format!("{name}{resolution}: {current}, {max}")
}

fn evaluate_refresh_rate(displays: &[DisplayRefresh]) -> (HardwareBadge, String, String, Option<String>) {
    let lines = displays
        .iter()
        .enumerate()
        .map(|(index, display)| display_status_line(display, index))
        .collect::<Vec<_>>();
    let any_data = displays
        .iter()
        .any(|display| display.current_hz.is_some() || display.max_hz.is_some());
    if displays.is_empty() || !any_data {
        return (
            HardwareBadge::UnableToVerify,
            "Windows did not report the current and maximum refresh rates, so Ferrite could not check them."
                .to_string(),
            "Some remote desktop sessions, virtual displays, and older drivers do not expose refresh-rate information. Check Settings > System > Display > Advanced display.".to_string(),
            None,
        );
    }
    let stuck: Vec<String> = displays
        .iter()
        .enumerate()
        .filter_map(|(index, display)| {
            let current = display.current_hz?;
            let max = display.max_hz?;
            if current <= 60 && max >= 120 {
                Some(display_status_line(display, index))
            } else {
                None
            }
        })
        .collect();
    if !stuck.is_empty() {
        return (
            HardwareBadge::ActionRecommended,
            "A high-refresh display is running at 60 Hz or lower. Set it to its highest refresh rate in Windows Settings."
                .to_string(),
            format!(
                "{}. A display that supports at least 120 Hz is currently limited to 60 Hz or less. Open Advanced display settings and choose the highest available refresh rate.",
                stuck.join("; ")
            ),
            Some(DISPLAY_SETTINGS_ADVANCED_URL.to_string()),
        );
    }

    let below_max: Vec<String> = displays
        .iter()
        .enumerate()
        .filter_map(|(index, display)| {
            let current = display.current_hz?;
            let max = display.max_hz?;
            if max >= 120 && current > 60 && current < max {
                Some(display_status_line(display, index))
            } else {
                None
            }
        })
        .collect();
    if !below_max.is_empty() {
        return (
            HardwareBadge::Info,
            "A high-refresh display is running below its maximum refresh rate, but it is not stuck at 60 Hz.".to_string(),
            format!(
                "{}. You can raise the refresh rate in Settings > System > Display > Advanced display if you want the extra smoothness.",
                below_max.join("; ")
            ),
            None,
        );
    }

    let valid_pairs = displays
        .iter()
        .filter(|display| display.current_hz.is_some() && display.max_hz.is_some())
        .count();
    if valid_pairs == 0 {
        return (
            HardwareBadge::UnableToVerify,
            "Windows reported partial display information, so Ferrite could not compare the current and maximum refresh rates."
                .to_string(),
            lines.join("; "),
            None,
        );
    }
    let high_refresh = displays.iter().any(|display| {
        display
            .current_hz
            .zip(display.max_hz)
            .is_some_and(|(current, max)| max >= 120 && current >= 120)
    });
    if high_refresh {
        (
            HardwareBadge::Optimal,
            "High refresh rate is active on your display.".to_string(),
            format!("{}. No refresh-rate change is needed.", lines.join("; ")),
            None,
        )
    } else {
        (
            HardwareBadge::Optimal,
            "Your display is running at its supported refresh rate.".to_string(),
            format!("{}. No refresh-rate change is needed.", lines.join("; ")),
            None,
        )
    }
}

// ---------------------------------------------------------------------------
// Security & Anti-Cheat Readiness
// ---------------------------------------------------------------------------

const SECURITY_TRADEOFF_NOTE: &str =
    "Memory Integrity and VBS add protection against kernel-level attacks. Some games can lose a small amount of performance while virtualization-based security is on; that is a security-versus-speed trade-off you can review in Windows Security.";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct SecurityProbe {
    secure_boot: Option<bool>,
    tpm_present: Option<bool>,
    tpm_ready: Option<bool>,
    tpm_version: Option<String>,
    vbs_status: Option<u32>,
    hvci_running: Option<bool>,
}

fn parse_security_probe(text: &str) -> Result<SecurityProbe, String> {
    let root = parse_json_object(text)?;
    if let Some(error) = optional_text(root.get("error")) {
        return Err(clean_fragment(&error, 180));
    }
    let probe = SecurityProbe {
        secure_boot: as_bool(root.get("secure_boot")),
        tpm_present: as_bool(root.get("tpm_present")),
        tpm_ready: as_bool(root.get("tpm_ready")),
        tpm_version: optional_text(root.get("tpm_version")),
        vbs_status: as_u32(root.get("vbs_status")),
        hvci_running: as_bool(root.get("hvci_running")),
    };
    if probe.secure_boot.is_none()
        && probe.tpm_present.is_none()
        && probe.tpm_ready.is_none()
        && probe.tpm_version.is_none()
        && probe.vbs_status.is_none()
        && probe.hvci_running.is_none()
    {
        return Err("Windows did not return Secure Boot, TPM, or Memory Integrity data.".to_string());
    }
    Ok(probe)
}

/// `Some(true)` = TPM 2.0 present and ready, `Some(false)` = absent / not
/// ready / older version, `None` = data missing.
fn tpm20_state(probe: &SecurityProbe) -> Option<bool> {
    let version_is_2 = probe
        .tpm_version
        .as_deref()
        .map(|version| version.to_ascii_lowercase().contains("2.0") || version.trim().starts_with('2'));
    let known_not_ready = probe.tpm_ready == Some(false)
        || probe.tpm_present == Some(false)
        || version_is_2 == Some(false);
    if known_not_ready {
        return Some(false);
    }
    if probe.tpm_present == Some(true) && probe.tpm_ready == Some(true) && version_is_2 == Some(true) {
        Some(true)
    } else {
        None
    }
}

fn memory_integrity_state(probe: &SecurityProbe) -> Option<bool> {
    match probe.hvci_running {
        Some(true) => Some(true),
        Some(false) => Some(false),
        None => match probe.vbs_status {
            Some(0) => Some(false),
            _ => None,
        },
    }
}

fn on_off_state(state: Option<bool>) -> &'static str {
    match state {
        Some(true) => "On",
        Some(false) => "Off",
        None => "Unable to verify",
    }
}

fn tpm_state_label(state: Option<bool>) -> &'static str {
    match state {
        Some(true) => "Ready (TPM 2.0)",
        Some(false) => "Not ready",
        None => "Unable to verify",
    }
}

fn memory_integrity_label(state: Option<bool>) -> &'static str {
    match state {
        Some(true) => "Running",
        Some(false) => "Off",
        None => "Unable to verify",
    }
}

fn evaluate_security_readiness(probe: &SecurityProbe) -> (HardwareBadge, String, String) {
    let boot = probe.secure_boot;
    let tpm = tpm20_state(probe);
    let memory = memory_integrity_state(probe);
    let detail = format!(
        "Secure Boot: {}. TPM 2.0: {}. Memory Integrity (VBS): {}. {}",
        on_off_state(boot),
        tpm_state_label(tpm),
        memory_integrity_label(memory),
        SECURITY_TRADEOFF_NOTE
    );
    if boot.is_none() && tpm.is_none() && memory.is_none() {
        return (
            HardwareBadge::UnableToVerify,
            "Ferrite could not read Secure Boot, TPM 2.0, and Memory Integrity status.".to_string(),
            detail,
        );
    }
    let mut missing: Vec<&str> = Vec::new();
    if boot == Some(false) {
        missing.push("Secure Boot is off");
    }
    if tpm == Some(false) {
        missing.push("TPM 2.0 is not ready");
    }
    if !missing.is_empty() {
        let mut summary = format!(
            "One or more anti-cheat requirements need attention: {}.",
            missing.join(" and ")
        );
        if boot != Some(true) || tpm != Some(true) {
            summary.push_str(
                " Many anti-cheat tools require Secure Boot and TPM 2.0; enable them in firmware or Windows Security.",
            );
        }
        return (HardwareBadge::ActionRecommended, summary, detail);
    }
    match (boot, tpm, memory) {
        (Some(true), Some(true), Some(true)) => (
            HardwareBadge::Optimal,
            "This PC is ready for security-focused games and anti-cheat tools. Secure Boot, TPM 2.0, and Memory Integrity are all on."
                .to_string(),
            detail,
        ),
        (Some(true), Some(true), Some(false)) => (
            HardwareBadge::Info,
            "Secure Boot and TPM 2.0 are ready, but Memory Integrity is off. Many anti-cheat tools only require Secure Boot and TPM 2.0."
                .to_string(),
            detail,
        ),
        (Some(true), Some(true), None) => (
            HardwareBadge::Info,
            "Secure Boot and TPM 2.0 are ready. Memory Integrity status could not be verified.".to_string(),
            detail,
        ),
        _ => (
            HardwareBadge::Info,
            "Some security readiness details could not be verified, but no required feature was found to be off."
                .to_string(),
            detail,
        ),
    }
}

// ---------------------------------------------------------------------------
// Windows probes
// ---------------------------------------------------------------------------

#[cfg(windows)]
fn run_powershell(script: &str, timeout: std::time::Duration) -> Result<String, String> {
    use std::io::Read;
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::time::Instant;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let bundled = crate::winutil::system32_dir()
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe");
    let executable = if bundled.is_file() {
        bundled
    } else {
        std::path::PathBuf::from("powershell.exe")
    };
    let mut child = Command::new(&executable)
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            script,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|_| "Windows PowerShell could not be started.".to_string())?;

    let mut stdout_pipe = child
        .stdout
        .take()
        .ok_or_else(|| "Could not read the PowerShell output.".to_string())?;
    let mut stderr_pipe = child
        .stderr
        .take()
        .ok_or_else(|| "Could not read the PowerShell error output.".to_string())?;
    let stdout_reader = std::thread::spawn(move || {
        let mut buffer = Vec::new();
        let _ = stdout_pipe.read_to_end(&mut buffer);
        buffer
    });
    let stderr_reader = std::thread::spawn(move || {
        let mut buffer = Vec::new();
        let _ = stderr_pipe.read_to_end(&mut buffer);
        buffer
    });

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = stdout_reader.join();
                    let _ = stderr_reader.join();
                    return Err("The Windows hardware query timed out.".to_string());
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = stdout_reader.join();
                let _ = stderr_reader.join();
                return Err("Could not wait for the Windows hardware query.".to_string());
            }
        }
    };
    let stdout = stdout_reader.join().unwrap_or_default();
    let stderr = stderr_reader.join().unwrap_or_default();
    let stdout = String::from_utf8_lossy(&stdout).into_owned();
    let stderr = String::from_utf8_lossy(&stderr).into_owned();
    if status.success() {
        Ok(stdout)
    } else {
        let detail = if stderr.trim().is_empty() {
            stdout.as_str()
        } else {
            stderr.as_str()
        };
        let cleaned = clean_fragment(detail, 180);
        if cleaned.is_empty() {
            Err(format!(
                "The Windows PowerShell query exited with code {}.",
                status.code().unwrap_or(-1)
            ))
        } else {
            Err(format!(
                "The Windows PowerShell query exited with code {}: {cleaned}",
                status.code().unwrap_or(-1)
            ))
        }
    }
}

#[cfg(windows)]
const REBAR_SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
try {
  if (-not ('FerriteBarProbe' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
public static class FerriteBarProbe {
    const int CR_SUCCESS = 0;
    const uint ALLOC_LOG_CONF = 2;
    const uint ResType_Mem = 1;
    const uint ResType_MemLarge = 7;
    [DllImport("CfgMgr32.dll", CharSet = CharSet.Unicode)]
    static extern int CM_Locate_DevNodeW(out uint pdnDevInst, string pDeviceID, uint ulFlags);
    [DllImport("CfgMgr32.dll")]
    static extern int CM_Get_First_Log_Conf(out IntPtr plcLogConf, uint dnDevInst, uint ulFlags);
    [DllImport("CfgMgr32.dll")]
    static extern int CM_Free_Log_Conf_Handle(IntPtr lcLogConf);
    [DllImport("CfgMgr32.dll")]
    static extern int CM_Get_Next_Res_Des(out IntPtr prdResDes, IntPtr rdResDes, uint ForResource, IntPtr pResourceID, uint ulFlags);
    [DllImport("CfgMgr32.dll")]
    static extern int CM_Free_Res_Des_Handle(IntPtr rdResDes);
    [DllImport("CfgMgr32.dll")]
    static extern int CM_Get_Res_Des_Data_Size(out uint pulSize, IntPtr rdResDes, uint ulFlags);
    [DllImport("CfgMgr32.dll")]
    static extern int CM_Get_Res_Des_Data(IntPtr rdResDes, [Out] byte[] Buffer, uint BufferLen, uint ulFlags);
    public class RangeInfo {
        public string kind;
        public string start;
        public string end;
    }
    public static RangeInfo[] Ranges(string instanceId) {
        uint devInst;
        if (CM_Locate_DevNodeW(out devInst, instanceId, 0) != CR_SUCCESS) return new RangeInfo[0];
        IntPtr logConf;
        if (CM_Get_First_Log_Conf(out logConf, devInst, ALLOC_LOG_CONF) != CR_SUCCESS) return new RangeInfo[0];
        List<RangeInfo> list = new List<RangeInfo>();
        try {
            uint[] types = new uint[] { ResType_Mem, ResType_MemLarge };
            foreach (uint type in types) {
                IntPtr res;
                if (CM_Get_Next_Res_Des(out res, logConf, type, IntPtr.Zero, 0) != CR_SUCCESS) continue;
                int guard = 0;
                while (guard++ < 256) {
                    uint size;
                    if (CM_Get_Res_Des_Data_Size(out size, res, 0) == CR_SUCCESS && size >= 24 && size <= 4096) {
                        byte[] data = new byte[size];
                        if (CM_Get_Res_Des_Data(res, data, size, 0) == CR_SUCCESS) {
                            ulong start = BitConverter.ToUInt64(data, 8);
                            ulong end = BitConverter.ToUInt64(data, 16);
                            if (end >= start) {
                                RangeInfo info = new RangeInfo();
                                info.kind = (type == ResType_MemLarge) ? "large" : "mem";
                                info.start = start.ToString();
                                info.end = end.ToString();
                                list.Add(info);
                            }
                        }
                    }
                    IntPtr next;
                    int cr = CM_Get_Next_Res_Des(out next, res, type, IntPtr.Zero, 0);
                    CM_Free_Res_Des_Handle(res);
                    if (cr != CR_SUCCESS) break;
                    res = next;
                }
            }
        } finally {
            CM_Free_Log_Conf_Handle(logConf);
        }
        return list.ToArray();
    }
}
'@ -ErrorAction Stop
  }
} catch {
  @{ gpus = @(); error = [string]$_.Exception.Message } | ConvertTo-Json -Depth 4 -Compress
  exit 0
}
$gpus = @(Get-CimInstance -ClassName Win32_VideoController -ErrorAction Stop | Where-Object { $_.PNPDeviceID } | ForEach-Object {
  $id = [string]$_.PNPDeviceID
  $ranges = @()
  if ($id -like 'PCI\*') {
    try {
      $ranges = @([FerriteBarProbe]::Ranges($id) | ForEach-Object {
        @{ kind = [string]$_.kind; start = [string]$_.start; end = [string]$_.end }
      })
    } catch {
      $ranges = @()
    }
  }
  @{
    name = [string]$_.Name
    pnp_id = $id
    adapter_ram = if ($null -ne $_.AdapterRAM) { [string]$_.AdapterRAM } else { '' }
    ranges = @($ranges)
  }
})
@{ gpus = @($gpus); error = $null } | ConvertTo-Json -Depth 6 -Compress
"#;

#[cfg(windows)]
const RAM_SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
try {
  $modules = @(Get-CimInstance -ClassName Win32_PhysicalMemory -ErrorAction Stop | ForEach-Object {
    @{
      speed = if ($null -ne $_.Speed) { [int64]$_.Speed } else { 0 }
      configured = if ($null -ne $_.ConfiguredClockSpeed) { [int64]$_.ConfiguredClockSpeed } else { 0 }
      capacity = if ($null -ne $_.Capacity) { [int64]$_.Capacity } else { 0 }
      locator = if ($_.DeviceLocator) { [string]$_.DeviceLocator } else { '' }
    }
  })
  @{ modules = @($modules); error = $null } | ConvertTo-Json -Depth 4 -Compress
} catch {
  @{ modules = @(); error = [string]$_.Exception.Message } | ConvertTo-Json -Depth 4 -Compress
}
"#;

#[cfg(windows)]
const DISPLAY_SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$compiled = $true
try {
  if (-not ('FerriteDisplayProbe' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
public static class FerriteDisplayProbe {
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    public struct DISPLAY_DEVICE {
        public int cb;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string DeviceName;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)] public string DeviceString;
        public int StateFlags;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)] public string DeviceID;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)] public string DeviceKey;
    }
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    public struct DEVMODE {
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string dmDeviceName;
        public short dmSpecVersion;
        public short dmDriverVersion;
        public short dmSize;
        public short dmDriverExtra;
        public int dmFields;
        public int dmPositionX;
        public int dmPositionY;
        public int dmDisplayOrientation;
        public int dmDisplayFixedOutput;
        public short dmColor;
        public short dmDuplex;
        public short dmYResolution;
        public short dmTTOption;
        public short dmCollate;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string dmFormName;
        public short dmLogPixels;
        public int dmBitsPerPel;
        public int dmPelsWidth;
        public int dmPelsHeight;
        public int dmDisplayFlags;
        public int dmDisplayFrequency;
        public int dmICMMethod;
        public int dmICMIntent;
        public int dmMediaType;
        public int dmDitherType;
        public int dmReserved1;
        public int dmReserved2;
        public int dmPanningWidth;
        public int dmPanningHeight;
    }
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern bool EnumDisplayDevices(string lpDevice, uint iDevNum, ref DISPLAY_DEVICE lpDisplayDevice, uint dwFlags);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern bool EnumDisplaySettingsEx(string lpszDeviceName, int iModeNum, ref DEVMODE lpDevMode, uint dwFlags);
    public class DisplayInfo {
        public string name;
        public int current;
        public int max;
        public int width;
        public int height;
    }
    public static DisplayInfo[] GetDisplays() {
        List<DisplayInfo> list = new List<DisplayInfo>();
        for (uint i = 0; i < 32; i++) {
            DISPLAY_DEVICE dev = new DISPLAY_DEVICE();
            dev.cb = Marshal.SizeOf(typeof(DISPLAY_DEVICE));
            if (!EnumDisplayDevices(null, i, ref dev, 0)) break;
            if ((dev.StateFlags & 0x1) == 0) continue;
            if ((dev.StateFlags & 0x8) != 0) continue;
            DEVMODE dm = new DEVMODE();
            dm.dmSize = (short)Marshal.SizeOf(typeof(DEVMODE));
            int current = 0;
            int width = 0;
            int height = 0;
            if (EnumDisplaySettingsEx(dev.DeviceName, -1, ref dm, 0)) {
                current = dm.dmDisplayFrequency;
                width = dm.dmPelsWidth;
                height = dm.dmPelsHeight;
            }
            int max = current;
            for (int m = 0; m < 2000; m++) {
                DEVMODE mode = new DEVMODE();
                mode.dmSize = (short)Marshal.SizeOf(typeof(DEVMODE));
                if (!EnumDisplaySettingsEx(dev.DeviceName, m, ref mode, 0)) break;
                if (mode.dmDisplayFrequency > max && mode.dmDisplayFrequency <= 1000) {
                    max = mode.dmDisplayFrequency;
                }
            }
            DisplayInfo info = new DisplayInfo();
            info.name = dev.DeviceName;
            info.current = current;
            info.max = max;
            info.width = width;
            info.height = height;
            list.Add(info);
        }
        return list.ToArray();
    }
}
'@ -ErrorAction Stop
  }
} catch {
  $compiled = $false
}
$displays = @()
if ($compiled) {
  try {
    $displays = @([FerriteDisplayProbe]::GetDisplays() | ForEach-Object {
      @{ name = [string]$_.name; current = [int]$_.current; max = [int]$_.max; width = [int]$_.width; height = [int]$_.height }
    })
  } catch {
    $displays = @()
  }
}
if ($displays.Count -eq 0) {
  try {
    $displays = @(Get-CimInstance -ClassName Win32_VideoController -ErrorAction Stop | Where-Object { $_.CurrentRefreshRate -gt 0 -or $_.MaxRefreshRate -gt 0 } | ForEach-Object {
      @{
        name = if ($_.Name) { [string]$_.Name } else { 'Display' }
        current = if ($null -ne $_.CurrentRefreshRate) { [int]$_.CurrentRefreshRate } else { 0 }
        max = if ($null -ne $_.MaxRefreshRate) { [int]$_.MaxRefreshRate } else { 0 }
        width = if ($null -ne $_.CurrentHorizontalResolution) { [int]$_.CurrentHorizontalResolution } else { 0 }
        height = if ($null -ne $_.CurrentVerticalResolution) { [int]$_.CurrentVerticalResolution } else { 0 }
      }
    })
  } catch {
    $displays = @()
  }
}
@{ displays = @($displays); error = $null } | ConvertTo-Json -Depth 4 -Compress
"#;

#[cfg(windows)]
const SECURITY_SCRIPT: &str = r#"
$ErrorActionPreference = 'SilentlyContinue'
$ProgressPreference = 'SilentlyContinue'
$secureBoot = $null
try {
  $value = Confirm-SecureBootUEFI -ErrorAction Stop
  if ($null -ne $value) { $secureBoot = [bool]$value }
} catch {
  $secureBoot = $null
}
if ($null -eq $secureBoot) {
  try {
    $sbState = Get-ItemProperty -Path 'HKLM:\SYSTEM\CurrentControlSet\Control\SecureBoot\State' -Name UEFISecureBootEnabled -ErrorAction Stop
    if ($null -ne $sbState.UEFISecureBootEnabled) { $secureBoot = ([int]$sbState.UEFISecureBootEnabled -ne 0) }
  } catch {
    $secureBoot = $null
  }
}
$tpmPresent = $null
$tpmReady = $null
$tpmVersion = ''
try {
  $tpm = Get-CimInstance -Namespace 'root\CIMV2\Security\MicrosoftTpm' -ClassName Win32_Tpm -ErrorAction Stop
  if ($null -ne $tpm) {
    $tpmPresent = $true
    $tpmReady = [bool]$tpm.IsEnabled_InitialValue -and [bool]$tpm.IsActivated_InitialValue
    $spec = [string]$tpm.SpecVersion
    if ($spec -match '2\.0') { $tpmVersion = '2.0' }
    elseif ($spec) { $tpmVersion = $spec.Split(',')[0].Trim() }
  }
} catch {
  try {
    $tpm = Get-Tpm -ErrorAction Stop
    if ($null -ne $tpm) {
      if ($null -ne $tpm.TpmPresent) { $tpmPresent = [bool]$tpm.TpmPresent }
      if ($null -ne $tpm.TpmReady) { $tpmReady = [bool]$tpm.TpmReady }
    }
  } catch {
    $tpmPresent = $null
  }
}
if ($null -eq $tpmPresent) {
  try {
    $pnpTpm = @(Get-PnpDevice -Class SecurityDevices -ErrorAction Stop | Where-Object { $_.FriendlyName -like '*Trusted Platform Module*' -or $_.InstanceId -like 'ACPI\MSFT0101*' })
    if ($pnpTpm.Count -gt 0) {
      $tpmPresent = $true
      $pnpName = [string]$pnpTpm[0].FriendlyName
      if ($pnpName -match '2\.0') { $tpmVersion = '2.0' }
      if ([string]$pnpTpm[0].Status -eq 'OK') { $tpmReady = $true }
    }
  } catch {
  }
}
$vbsStatus = $null
$hvciRunning = $null
try {
  $guard = Get-CimInstance -Namespace 'root\Microsoft\Windows\DeviceGuard' -ClassName Win32_DeviceGuard -ErrorAction Stop
  if ($null -ne $guard) {
    if ($null -ne $guard.VirtualizationBasedSecurityStatus) { $vbsStatus = [int]$guard.VirtualizationBasedSecurityStatus }
    $services = @($guard.SecurityServicesRunning)
    if ($null -ne $guard.SecurityServicesRunning) { $hvciRunning = [bool]($services -contains 2) }
  }
} catch {
  $vbsStatus = $null
  $hvciRunning = $null
}
@{
  secure_boot = $secureBoot
  tpm_present = $tpmPresent
  tpm_ready = $tpmReady
  tpm_version = $tpmVersion
  vbs_status = $vbsStatus
  hvci_running = $hvciRunning
  error = $null
} | ConvertTo-Json -Depth 4 -Compress
"#;

fn check_with(
    id: &str,
    title: &str,
    evaluated: Result<(HardwareBadge, String, String, Option<String>, Option<String>), String>,
    fallback_summary: &str,
) -> HardwareCheck {
    match evaluated {
        Ok((badge, summary, detail, tip, action_url)) => HardwareCheck {
            id: id.to_string(),
            title: title.to_string(),
            badge,
            summary,
            detail,
            tip,
            action_url,
        },
        Err(message) => HardwareCheck {
            id: id.to_string(),
            title: title.to_string(),
            badge: HardwareBadge::UnableToVerify,
            summary: fallback_summary.to_string(),
            detail: format!("The read-only Windows query did not complete: {}", clean_fragment(&message, 220)),
            tip: None,
            action_url: None,
        },
    }
}

#[cfg(windows)]
fn scan_windows() -> Vec<HardwareCheck> {
    use std::time::Duration;

    let rebar = check_with(
        "resizable-bar",
        "Resizable BAR (ReBAR / SAM)",
        (|| {
            let output = run_powershell(REBAR_SCRIPT, Duration::from_secs(30))?;
            let gpus = parse_gpus(&output)?;
            let (badge, summary, detail, tip) = evaluate_resizable_bar(&gpus);
            Ok((badge, summary, detail, tip, None))
        })(),
        "Ferrite could not verify whether Resizable BAR is enabled.",
    );

    let ram = check_with(
        "ram-speed",
        "RAM Speed (XMP / EXPO)",
        (|| {
            let output = run_powershell(RAM_SCRIPT, Duration::from_secs(15))?;
            let modules = parse_ram_modules(&output)?;
            let (badge, summary, detail) = evaluate_ram_speed(&modules);
            Ok((badge, summary, detail, None, None))
        })(),
        "Ferrite could not verify the memory speed.",
    );

    let refresh = check_with(
        "refresh-rate",
        "Monitor Refresh Rate",
        (|| {
            let output = run_powershell(DISPLAY_SCRIPT, Duration::from_secs(30))?;
            let displays = parse_displays(&output)?;
            let (badge, summary, detail, action_url) = evaluate_refresh_rate(&displays);
            Ok((badge, summary, detail, None, action_url))
        })(),
        "Ferrite could not verify the display refresh rate.",
    );

    let security = check_with(
        "security-readiness",
        "Security & Anti-Cheat Readiness",
        (|| {
            let output = run_powershell(SECURITY_SCRIPT, Duration::from_secs(20))?;
            let probe = parse_security_probe(&output)?;
            let (badge, summary, detail) = evaluate_security_readiness(&probe);
            Ok((badge, summary, detail, None, None))
        })(),
        "Ferrite could not verify Secure Boot, TPM 2.0, and Memory Integrity status.",
    );

    vec![rebar, ram, refresh, security]
}

#[cfg_attr(windows, allow(dead_code))]
fn fallback_checks(reason: &str) -> Vec<HardwareCheck> {
    let entries = [
        ("resizable-bar", "Resizable BAR (ReBAR / SAM)"),
        ("ram-speed", "RAM Speed (XMP / EXPO)"),
        ("refresh-rate", "Monitor Refresh Rate"),
        ("security-readiness", "Security & Anti-Cheat Readiness"),
    ];
    entries
        .into_iter()
        .map(|(id, title)| HardwareCheck {
            id: id.to_string(),
            title: title.to_string(),
            badge: HardwareBadge::UnableToVerify,
            summary: format!("{} could not be checked on this system.", title),
            detail: reason.to_string(),
            tip: None,
            action_url: None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gpu(name: &str, pnp_id: &str, ranges: Vec<GpuMemoryRange>) -> GpuInfo {
        GpuInfo {
            name: name.to_string(),
            pnp_id: pnp_id.to_string(),
            adapter_ram: None,
            ranges,
        }
    }

    fn range(kind: GpuRangeKind, start: u64, size: u64) -> GpuMemoryRange {
        GpuMemoryRange {
            kind,
            start,
            end: start + size - 1,
        }
    }

    #[test]
    fn badge_labels_are_stable() {
        assert_eq!(HardwareBadge::Optimal.label(), "Optimal");
        assert_eq!(HardwareBadge::ActionRecommended.label(), "Action Recommended");
        assert_eq!(HardwareBadge::Info.label(), "Info");
        assert_eq!(HardwareBadge::UnableToVerify.label(), "Unable to verify");
    }

    #[test]
    fn gpu_selection_prefers_discrete_over_integrated_and_skips_virtual() {
        let gpus = vec![
            gpu("Intel(R) UHD Graphics 770", r"PCI\VEN_8086&DEV_4680", vec![]),
            gpu("Microsoft Basic Display Adapter", r"PCI\VEN_1414&DEV_008C", vec![]),
            gpu(
                "NVIDIA GeForce RTX 4070",
                r"PCI\VEN_10DE&DEV_2786",
                vec![range(GpuRangeKind::Large, ABOVE_4G, 16 * 1024 * 1024 * 1024)],
            ),
        ];
        let primary = select_primary_discrete_gpu(&gpus).expect("NVIDIA GPU should be selected");
        assert_eq!(primary.name, "NVIDIA GeForce RTX 4070");
    }

    #[test]
    fn gpu_selection_handles_amd_intel_arc_and_integrated_only() {
        let amd_and_arc = vec![
            gpu("Intel(R) Arc(TM) A770 Graphics", r"PCI\VEN_8086&DEV_56A0", vec![]),
            gpu("AMD Radeon RX 7900 XTX", r"PCI\VEN_1002&DEV_744C", vec![]),
        ];
        assert_eq!(
            select_primary_discrete_gpu(&amd_and_arc).map(|gpu| gpu.name.as_str()),
            Some("AMD Radeon RX 7900 XTX")
        );
        let arc_only = vec![gpu(
            "Intel(R) Arc(TM) A750 Graphics",
            r"PCI\VEN_8086&DEV_56A1",
            vec![],
        )];
        assert_eq!(
            select_primary_discrete_gpu(&arc_only).map(|gpu| gpu.name.as_str()),
            Some("Intel(R) Arc(TM) A750 Graphics")
        );
        let integrated_only = vec![
            gpu("Intel(R) Iris(R) Xe Graphics", r"PCI\VEN_8086&DEV_46A6", vec![]),
            gpu("AMD Radeon(TM) Graphics", r"PCI\VEN_1002&DEV_164E", vec![]),
            gpu("Microsoft Basic Display Adapter", r"PCI\VEN_1414&DEV_008C", vec![]),
        ];
        assert!(select_primary_discrete_gpu(&integrated_only).is_none());
    }

    #[test]
    fn parse_gpus_reads_powershell_json_and_tolerates_strings() {
        let raw = r#"{
            "gpus": [{
                "name": "NVIDIA GeForce RTX 3060",
                "pnp_id": "PCI\\VEN_10DE&DEV_2504",
                "adapter_ram": "4293918720",
                "ranges": [
                    {"kind": "mem", "start": "4294967296", "end": "21474836479"},
                    {"kind": "large", "start": "0x100000000", "end": "0x10FFFFFFFFF"}
                ]
            }]
        }"#;
        let gpus = parse_gpus(raw).expect("valid GPU JSON");
        assert_eq!(gpus.len(), 1);
        assert_eq!(gpus[0].ranges.len(), 2);
        assert_eq!(gpus[0].ranges[0].size(), 16 * 1024 * 1024 * 1024);
        assert_eq!(gpus[0].ranges[1].kind, GpuRangeKind::Large);
        assert_eq!(gpus[0].adapter_ram, Some(4_293_918_720));
    }

    #[test]
    fn rebar_enabled_when_large_64bit_range_present() {
        let gpus = vec![gpu(
            "NVIDIA GeForce RTX 4070",
            r"PCI\VEN_10DE&DEV_2786",
            vec![
                range(GpuRangeKind::Mem, 0xC000_0000, 256 * 1024 * 1024),
                range(GpuRangeKind::Large, ABOVE_4G, 12 * 1024 * 1024 * 1024),
            ],
        )];
        let (badge, summary, detail, tip) = evaluate_resizable_bar(&gpus);
        assert_eq!(badge, HardwareBadge::Optimal);
        assert!(summary.contains("Resizable BAR appears to be enabled"));
        assert!(detail.contains("Large Memory Range"));
        assert!(tip.is_none());
    }

    #[test]
    fn rebar_off_recommends_bios_tip() {
        let gpus = vec![gpu(
            "NVIDIA GeForce RTX 3060",
            r"PCI\VEN_10DE&DEV_2504",
            vec![range(GpuRangeKind::Mem, 0xD000_0000, 256 * 1024 * 1024)],
        )];
        let (badge, summary, detail, tip) = evaluate_resizable_bar(&gpus);
        assert_eq!(badge, HardwareBadge::ActionRecommended);
        assert!(summary.contains("does not appear to be enabled"));
        assert!(detail.contains("no Large Memory Range"));
        let tip = tip.expect("ReBAR BIOS tip");
        assert!(tip.contains("Above 4G Decoding"));
        assert!(tip.contains("Resizable BAR"));
    }

    #[test]
    fn rebar_small_range_above_4g_is_not_enough() {
        let gpus = vec![gpu(
            "AMD Radeon RX 6600",
            r"PCI\VEN_1002&DEV_73FF",
            vec![range(GpuRangeKind::Mem, ABOVE_4G, 256 * 1024 * 1024)],
        )];
        let (badge, _, _, tip) = evaluate_resizable_bar(&gpus);
        assert_eq!(badge, HardwareBadge::ActionRecommended);
        assert!(tip.is_some());
    }

    #[test]
    fn rebar_missing_gpu_or_ranges_is_unable_to_verify() {
        let (badge, _, _, tip) = evaluate_resizable_bar(&[]);
        assert_eq!(badge, HardwareBadge::UnableToVerify);
        assert!(tip.is_none());
        let gpus = vec![gpu(
            "NVIDIA GeForce RTX 3060",
            r"PCI\VEN_10DE&DEV_2504",
            vec![],
        )];
        let (badge, summary, _, _) = evaluate_resizable_bar(&gpus);
        assert_eq!(badge, HardwareBadge::UnableToVerify);
        assert!(summary.contains("could not be verified"));
    }

    fn module(capacity_gb: u64, rated: Option<u32>, configured: Option<u32>) -> RamModule {
        RamModule {
            capacity_bytes: Some(capacity_gb * 1024 * 1024 * 1024),
            rated_mhz: rated,
            configured_mhz: configured,
            locator: None,
        }
    }

    #[test]
    fn ram_at_rated_speed_with_matched_sticks_is_optimal() {
        let modules = vec![module(16, Some(3200), Some(3200)), module(16, Some(3200), Some(3200))];
        let (badge, summary, _) = evaluate_ram_speed(&modules);
        assert_eq!(badge, HardwareBadge::Optimal);
        assert!(summary.contains("rated speed"));
    }

    #[test]
    fn ram_below_rated_speed_flags_xmp_expo() {
        let modules = vec![module(16, Some(3200), Some(2133)), module(16, Some(3200), Some(2133))];
        let (badge, summary, detail) = evaluate_ram_speed(&modules);
        assert_eq!(badge, HardwareBadge::ActionRecommended);
        assert!(summary.contains("XMP") || summary.contains("EXPO"));
        assert!(summary.contains("below its rated speed"));
        assert!(detail.contains("2133 MHz") && detail.contains("3200 MHz"));
        assert!(detail.contains("XMP"));
        assert!(detail.contains("EXPO"));
    }

    #[test]
    fn ram_slightly_below_rated_within_ten_percent_is_not_flagged() {
        // 2933 is about 91.7% of 3200; that is close enough not to be noise.
        let modules = vec![module(16, Some(3200), Some(2933)), module(16, Some(3200), Some(2933))];
        let (badge, _, _) = evaluate_ram_speed(&modules);
        assert_eq!(badge, HardwareBadge::Optimal);
    }

    #[test]
    fn ram_mismatched_sticks_are_flagged() {
        let modules = vec![module(16, Some(3200), Some(3200)), module(16, Some(3200), Some(2400))];
        let (badge, summary, detail) = evaluate_ram_speed(&modules);
        assert_eq!(badge, HardwareBadge::ActionRecommended);
        assert!(summary.contains("different speeds"));
        assert!(detail.contains("2400 MHz"));
        assert!(detail.contains("XMP") || detail.contains("EXPO"));
    }

    #[test]
    fn ram_single_stick_at_rated_speed_is_info() {
        let modules = vec![module(16, Some(3200), Some(3200))];
        let (badge, summary, _) = evaluate_ram_speed(&modules);
        assert_eq!(badge, HardwareBadge::Info);
        assert!(summary.contains("single memory module"));
    }

    #[test]
    fn ram_missing_configured_speed_is_unable_to_verify() {
        let modules = vec![module(16, Some(3200), None)];
        let (badge, _, _) = evaluate_ram_speed(&modules);
        assert_eq!(badge, HardwareBadge::UnableToVerify);
    }

    #[test]
    fn ram_missing_rated_speed_is_unable_to_verify_when_consistent() {
        let modules = vec![module(16, None, Some(3200)), module(16, None, Some(3200))];
        let (badge, _, _) = evaluate_ram_speed(&modules);
        assert_eq!(badge, HardwareBadge::UnableToVerify);
    }

    #[test]
    fn ram_empty_is_unable_to_verify() {
        let (badge, _, _) = evaluate_ram_speed(&[]);
        assert_eq!(badge, HardwareBadge::UnableToVerify);
    }

    fn display(name: &str, current: Option<u32>, max: Option<u32>) -> DisplayRefresh {
        DisplayRefresh {
            name: name.to_string(),
            current_hz: current,
            max_hz: max,
            width: Some(2560),
            height: Some(1440),
        }
    }

    #[test]
    fn refresh_stuck_at_60_on_high_refresh_display_offers_settings_url() {
        let displays = vec![display(r"\\.\DISPLAY1", Some(60), Some(144))];
        let (badge, summary, detail, url) = evaluate_refresh_rate(&displays);
        assert_eq!(badge, HardwareBadge::ActionRecommended);
        assert!(summary.contains("60 Hz"));
        assert!(detail.contains("144 Hz"));
        assert_eq!(url.as_deref(), Some(DISPLAY_SETTINGS_ADVANCED_URL));
    }

    #[test]
    fn refresh_high_refresh_active_is_optimal_and_no_button() {
        let displays = vec![display(r"\\.\DISPLAY1", Some(144), Some(144))];
        let (badge, _, _, url) = evaluate_refresh_rate(&displays);
        assert_eq!(badge, HardwareBadge::Optimal);
        assert!(url.is_none());
    }

    #[test]
    fn refresh_standard_60hz_display_is_optimal() {
        let displays = vec![display(r"\\.\DISPLAY1", Some(60), Some(60))];
        let (badge, _, _, url) = evaluate_refresh_rate(&displays);
        assert_eq!(badge, HardwareBadge::Optimal);
        assert!(url.is_none());
    }

    #[test]
    fn refresh_between_60_and_max_is_info_without_button() {
        let displays = vec![display(r"\\.\DISPLAY1", Some(120), Some(144))];
        let (badge, _, _, url) = evaluate_refresh_rate(&displays);
        assert_eq!(badge, HardwareBadge::Info);
        assert!(url.is_none());
    }

    #[test]
    fn refresh_multiple_displays_flags_only_stuck_high_refresh() {
        let displays = vec![
            display(r"\\.\DISPLAY1", Some(144), Some(144)),
            display(r"\\.\DISPLAY2", Some(59), Some(165)),
        ];
        let (badge, _, detail, url) = evaluate_refresh_rate(&displays);
        assert_eq!(badge, HardwareBadge::ActionRecommended);
        assert!(detail.contains("DISPLAY2"));
        assert_eq!(url.as_deref(), Some(DISPLAY_SETTINGS_ADVANCED_URL));
    }

    #[test]
    fn refresh_missing_data_is_unable_to_verify() {
        let (badge, _, _, url) = evaluate_refresh_rate(&[]);
        assert_eq!(badge, HardwareBadge::UnableToVerify);
        assert!(url.is_none());
        let unknown = vec![display(r"\\.\DISPLAY1", None, None)];
        let (badge, _, _, _) = evaluate_refresh_rate(&unknown);
        assert_eq!(badge, HardwareBadge::UnableToVerify);
    }

    #[test]
    fn parse_displays_reads_json_and_ignores_unknown_rates() {
        let raw = r#"{"displays":[{"name":"\\\\.\\DISPLAY1","current":60,"max":144,"width":1920,"height":1080},{"name":"Display 2","current":0,"max":0}]}"#;
        let displays = parse_displays(raw).expect("valid display JSON");
        assert_eq!(displays.len(), 1);
        assert_eq!(displays[0].current_hz, Some(60));
        assert_eq!(displays[0].max_hz, Some(144));
    }

    fn parsed_security(json: &str) -> SecurityProbe {
        parse_security_probe(json).expect("valid security JSON")
    }

    #[test]
    fn security_all_ready_is_optimal_with_neutral_tradeoff_note() {
        let probe = parsed_security(
            r#"{"secure_boot":true,"tpm_present":true,"tpm_ready":true,"tpm_version":"2.0","vbs_status":2,"hvci_running":true}"#,
        );
        let (badge, summary, detail) = evaluate_security_readiness(&probe);
        assert_eq!(badge, HardwareBadge::Optimal);
        assert!(summary.contains("ready"));
        assert!(detail.contains("Secure Boot: On"));
        assert!(detail.contains("TPM 2.0: Ready"));
        assert!(detail.contains("Memory Integrity (VBS): Running"));
        assert!(detail.contains("security-versus-speed trade-off"));
    }

    #[test]
    fn security_secure_boot_off_recommends_action() {
        let probe = parsed_security(
            r#"{"secure_boot":false,"tpm_present":true,"tpm_ready":true,"tpm_version":"2.0","vbs_status":2,"hvci_running":true}"#,
        );
        let (badge, summary, detail) = evaluate_security_readiness(&probe);
        assert_eq!(badge, HardwareBadge::ActionRecommended);
        assert!(summary.contains("Secure Boot is off"));
        assert!(detail.contains("Secure Boot: Off"));
    }

    #[test]
    fn security_tpm_12_or_not_ready_is_action() {
        let probe = parsed_security(
            r#"{"secure_boot":true,"tpm_present":true,"tpm_ready":true,"tpm_version":"1.2","vbs_status":2,"hvci_running":true}"#,
        );
        let (badge, summary, _) = evaluate_security_readiness(&probe);
        assert_eq!(badge, HardwareBadge::ActionRecommended);
        assert!(summary.contains("TPM 2.0 is not ready"));
    }

    #[test]
    fn security_memory_integrity_off_is_info_with_neutral_note() {
        let probe = parsed_security(
            r#"{"secure_boot":true,"tpm_present":true,"tpm_ready":true,"tpm_version":"2.0","vbs_status":0,"hvci_running":false}"#,
        );
        let (badge, summary, detail) = evaluate_security_readiness(&probe);
        assert_eq!(badge, HardwareBadge::Info);
        assert!(summary.contains("Memory Integrity is off"));
        assert!(detail.contains("security-versus-speed trade-off"));
    }

    #[test]
    fn security_partial_data_is_info_not_false_alarm() {
        let probe = parsed_security(r#"{"secure_boot":true,"tpm_present":null,"tpm_ready":null,"tpm_version":"","vbs_status":null,"hvci_running":null}"#);
        let (badge, summary, _) = evaluate_security_readiness(&probe);
        assert_eq!(badge, HardwareBadge::Info);
        assert!(summary.contains("could not be verified"));
    }

    #[test]
    fn security_all_missing_is_unable_to_verify_or_parse_error() {
        assert!(parse_security_probe(r#"{"secure_boot":null,"tpm_present":null}"#).is_err());
        let probe = SecurityProbe::default();
        let (badge, _, _) = evaluate_security_readiness(&probe);
        assert_eq!(badge, HardwareBadge::UnableToVerify);
    }

    #[test]
    fn parse_ram_modules_reads_json_and_skips_zeroes() {
        let raw = r#"{"modules":[{"speed":3200,"configured":2133,"capacity":17179869184,"locator":"DIMM_A1"},{"speed":0,"configured":0,"capacity":8589934592,"locator":""}]}"#;
        let modules = parse_ram_modules(raw).expect("valid RAM JSON");
        assert_eq!(modules.len(), 2);
        assert_eq!(modules[0].rated_mhz, Some(3200));
        assert_eq!(modules[0].configured_mhz, Some(2133));
        assert_eq!(modules[1].rated_mhz, None);
        assert_eq!(modules[1].configured_mhz, None);
    }

    #[test]
    fn json_payload_strips_bom_and_chatter() {
        let text = "\u{feff}warning: something\r\n{\"modules\":[]}\r\n";
        assert_eq!(json_payload(text), Some("{\"modules\":[]}"));
        assert!(parse_json_object("not json").is_err());
    }

    #[test]
    fn scan_returns_all_four_cards_in_order() {
        let checks = scan_hardware_checks();
        let ids: Vec<&str> = checks.iter().map(|check| check.id.as_str()).collect();
        assert_eq!(
            ids,
            vec!["resizable-bar", "ram-speed", "refresh-rate", "security-readiness"]
        );
        for check in &checks {
            assert!(!check.summary.trim().is_empty());
            assert!(!check.detail.trim().is_empty());
        }
    }
}
