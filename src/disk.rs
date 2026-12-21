//! Disk health and S.M.A.R.T. inspection (CrystalDiskInfo-style) with local
//! Windows APIs only.
//!
//! The platform-independent part (parsers, health assessment, formatting, and
//! report text) is always compiled and host-tested. Device enumeration and
//! IOCTL calls live behind `#[cfg(windows)]`.

use crate::util::format_bytes;

pub const BUS_NVME: i32 = 17;
pub const BUS_USB: i32 = 7;

const NVME_DATA_TYPE_IDENTIFY: u32 = 1;
const NVME_DATA_TYPE_LOG_PAGE: u32 = 2;
const NVME_IDENTIFY_CNS_CONTROLLER: u32 = 1;
const NVME_LOG_PAGE_HEALTH_INFO: u32 = 2;

// ---------------------------------------------------------------------------
// Data model
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HealthRating {
    Good,
    Caution,
    Bad,
    Unknown,
}

impl HealthRating {
    pub fn label(self) -> &'static str {
        match self {
            HealthRating::Good => "Good",
            HealthRating::Caution => "Caution",
            HealthRating::Bad => "Bad",
            HealthRating::Unknown => "Unknown",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKind {
    Ssd,
    Hdd,
    Unknown,
}

impl MediaKind {
    pub fn label(self) -> &'static str {
        match self {
            MediaKind::Ssd => "SSD",
            MediaKind::Hdd => "HDD",
            MediaKind::Unknown => "Unknown",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SmartAttribute {
    pub id: u8,
    pub name: &'static str,
    pub value: u8,
    pub worst: u8,
    pub threshold: Option<u8>,
    pub pre_fail: bool,
    pub raw: u64,
    pub raw_display: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NvmeHealth {
    pub critical_warning: u8,
    pub temperature_c: Option<i32>,
    pub available_spare: u8,
    pub available_spare_threshold: u8,
    pub percentage_used: u8,
    pub data_units_read: u128,
    pub data_units_written: u128,
    pub host_read_commands: u128,
    pub host_write_commands: u128,
    pub controller_busy_minutes: u128,
    pub power_cycles: u128,
    pub power_on_hours: u128,
    pub unsafe_shutdowns: u128,
    pub media_errors: u128,
    pub error_log_entries: u128,
    pub warning_temp_minutes: u32,
    pub critical_temp_minutes: u32,
    /// Temperature sensors that returned a valid reading, as `(sensor number, °C)`.
    pub temp_sensors_c: Vec<(u8, i32)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NvmeIdentity {
    pub model: String,
    pub serial: String,
    pub firmware: String,
}

#[derive(Clone, Debug)]
pub struct DiskInfo {
    pub number: u32,
    pub model: String,
    pub serial: String,
    pub firmware: String,
    pub bus: &'static str,
    pub capacity_bytes: Option<u64>,
    pub media: MediaKind,
    pub drive_letters: Vec<String>,
    pub temperature_c: Option<i32>,
    pub temperature_warning_c: Option<i32>,
    pub temperature_critical_c: Option<i32>,
    pub health: HealthRating,
    pub health_summary: String,
    pub health_notes: Vec<String>,
    pub health_hint: Option<String>,
    pub predict_failure: Option<bool>,
    pub power_on_hours: Option<u64>,
    pub power_cycles: Option<u64>,
    pub life_remaining_percent: Option<u8>,
    pub host_reads_bytes: Option<u64>,
    pub host_writes_bytes: Option<u64>,
    pub smart_attributes: Vec<SmartAttribute>,
    pub nvme: Option<NvmeHealth>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceDescriptor {
    pub vendor: String,
    pub product: String,
    pub revision: String,
    pub serial: String,
    pub bus_code: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TemperatureReading {
    pub current_c: Option<i32>,
    pub warning_c: Option<i32>,
    pub critical_c: Option<i32>,
}

// ---------------------------------------------------------------------------
// Small parsing helpers
// ---------------------------------------------------------------------------

fn read_u16_le(data: &[u8], offset: usize) -> Option<u16> {
    let slice = data.get(offset..offset.checked_add(2)?)?;
    let mut bytes = [0u8; 2];
    bytes.copy_from_slice(slice);
    Some(u16::from_le_bytes(bytes))
}

fn read_i16_le(data: &[u8], offset: usize) -> Option<i16> {
    read_u16_le(data, offset).map(|value| value as i16)
}

fn read_u32_le(data: &[u8], offset: usize) -> Option<u32> {
    let slice = data.get(offset..offset.checked_add(4)?)?;
    let mut bytes = [0u8; 4];
    bytes.copy_from_slice(slice);
    Some(u32::from_le_bytes(bytes))
}

fn read_u64_le(data: &[u8], offset: usize) -> Option<u64> {
    let slice = data.get(offset..offset.checked_add(8)?)?;
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(slice);
    Some(u64::from_le_bytes(bytes))
}

fn read_i64_le(data: &[u8], offset: usize) -> Option<i64> {
    read_u64_le(data, offset).map(|value| value as i64)
}

fn read_u128_le(data: &[u8], offset: usize) -> Option<u128> {
    let slice = data.get(offset..offset.checked_add(16)?)?;
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(slice);
    Some(u128::from_le_bytes(bytes))
}

fn read_raw_u64(bytes: &[u8]) -> u64 {
    let mut value = 0u64;
    for (index, byte) in bytes.iter().take(8).enumerate() {
        value |= (*byte as u64) << (index * 8);
    }
    value
}

fn clean_text(text: &str) -> String {
    text.chars()
        .filter(|character| !character.is_control())
        .collect::<String>()
        .trim()
        .to_string()
}

fn descriptor_string(data: &[u8], offset: u32) -> String {
    let start = offset as usize;
    if start < 36 || start >= data.len() {
        return String::new();
    }
    let tail = &data[start..];
    let end = tail.iter().position(|byte| *byte == 0).unwrap_or(tail.len());
    clean_text(&String::from_utf8_lossy(&tail[..end]))
}

fn fixed_ascii(data: &[u8], offset: usize, length: usize) -> String {
    let Some(slice) = data.get(offset..offset.saturating_add(length)) else {
        return String::new();
    };
    let end = slice.iter().position(|byte| *byte == 0).unwrap_or(slice.len());
    clean_text(&String::from_utf8_lossy(&slice[..end]))
}

fn plausible_celsius(value: i16) -> Option<i32> {
    if (-40..=125).contains(&value) {
        Some(value as i32)
    } else {
        None
    }
}

fn plausible_limit(value: Option<i32>) -> Option<i32> {
    value.filter(|limit| (1..=120).contains(limit))
}

// ---------------------------------------------------------------------------
// Public formatting helpers
// ---------------------------------------------------------------------------

pub fn group_digits(value: u64) -> String {
    group_digits_u128(value as u128)
}

fn group_digits_u128(value: u128) -> String {
    if value == 0 {
        return "0".to_string();
    }
    let mut digits = Vec::new();
    let mut remaining = value;
    while remaining > 0 {
        digits.push((remaining % 10) as u8);
        remaining /= 10;
    }
    let mut text = String::new();
    for (index, digit) in digits.iter().rev().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            text.push(',');
        }
        text.push((b'0' + *digit) as char);
    }
    text
}

pub fn bus_label(code: i32) -> &'static str {
    match code {
        1 => "SCSI",
        2 => "ATAPI",
        3 => "ATA",
        4 => "IEEE 1394",
        5 => "SSA",
        6 => "Fibre Channel",
        7 => "USB",
        8 => "RAID",
        9 => "iSCSI",
        10 => "SAS",
        11 => "SATA",
        12 => "SD",
        13 => "eMMC",
        14 => "Virtual",
        15 => "File-backed virtual",
        16 => "Storage Spaces",
        17 => "NVMe",
        18 => "SCM",
        19 => "UFS",
        _ => "Unknown",
    }
}

pub fn nvme_data_units_bytes(units: u128) -> u64 {
    let bytes = units.saturating_mul(512_000);
    u64::try_from(bytes).unwrap_or(u64::MAX)
}

// ---------------------------------------------------------------------------
// Windows descriptor and IOCTL output parsers
// ---------------------------------------------------------------------------

pub fn parse_device_descriptor(data: &[u8]) -> Option<DeviceDescriptor> {
    if data.len() < 36 {
        return None;
    }
    Some(DeviceDescriptor {
        vendor: descriptor_string(data, read_u32_le(data, 12)?),
        product: descriptor_string(data, read_u32_le(data, 16)?),
        revision: descriptor_string(data, read_u32_le(data, 20)?),
        serial: descriptor_string(data, read_u32_le(data, 24)?),
        bus_code: read_u32_le(data, 28)? as i32,
    })
}

pub fn parse_disk_size(data: &[u8]) -> Option<u64> {
    if data.len() < 32 {
        return None;
    }
    let size = read_i64_le(data, 24)?;
    if size > 0 {
        Some(size as u64)
    } else {
        None
    }
}

pub fn parse_temperature_descriptor(data: &[u8]) -> Option<TemperatureReading> {
    if data.len() < 24 {
        return None;
    }
    let critical_c = read_i16_le(data, 8).and_then(plausible_celsius);
    let warning_desc = read_i16_le(data, 10).and_then(plausible_celsius);
    let count = read_u16_le(data, 12)? as usize;
    let max_entries = ((data.len() - 24) / 16).min(32);
    let entries = count.min(max_entries);
    let mut index_zero: Option<(i32, Option<i32>)> = None;
    let mut first: Option<(i32, Option<i32>)> = None;
    for index in 0..entries {
        let offset = 24 + index * 16;
        let Some(info_index) = read_u16_le(data, offset) else {
            continue;
        };
        let Some(temperature) = read_i16_le(data, offset + 2).and_then(plausible_celsius) else {
            continue;
        };
        let over = read_i16_le(data, offset + 4).and_then(plausible_celsius);
        if info_index == 0 {
            index_zero = Some((temperature, over));
            break;
        }
        if first.is_none() {
            first = Some((temperature, over));
        }
    }
    let chosen = index_zero.or(first);
    Some(TemperatureReading {
        current_c: chosen.map(|(temperature, _)| temperature),
        warning_c: warning_desc.or_else(|| chosen.and_then(|(_, over)| over)),
        critical_c,
    })
}

pub fn parse_volume_disk_numbers(data: &[u8]) -> Vec<u32> {
    let Some(count) = read_u32_le(data, 0) else {
        return Vec::new();
    };
    let max_extents = (data.len().saturating_sub(8) / 24) as u32;
    let count = count.min(max_extents).min(32);
    let mut numbers = Vec::new();
    for index in 0..count as usize {
        if let Some(number) = read_u32_le(data, 8 + index * 24) {
            if !numbers.contains(&number) {
                numbers.push(number);
            }
        }
    }
    numbers
}

pub fn parse_nvme_protocol_result(buffer: &[u8], expected_len: usize) -> Option<Vec<u8>> {
    if buffer.len() < 48 {
        return None;
    }
    let version = read_u32_le(buffer, 0)?;
    let size = read_u32_le(buffer, 4)?;
    if version != 48 || size != 48 {
        return None;
    }
    if read_u32_le(buffer, 8)? != 3 {
        return None;
    }
    let data_offset = read_u32_le(buffer, 24)? as usize;
    let data_length = read_u32_le(buffer, 28)? as usize;
    if data_offset < 40 {
        return None;
    }
    let start = 8usize.checked_add(data_offset)?;
    if start > buffer.len() {
        return None;
    }
    if data_length < expected_len {
        return None;
    }
    let end = start.checked_add(data_length)?;
    if end > buffer.len() {
        return None;
    }
    Some(buffer[start..start + expected_len].to_vec())
}

// ---------------------------------------------------------------------------
// S.M.A.R.T. parsing
// ---------------------------------------------------------------------------

pub fn smart_attribute_name(id: u8) -> &'static str {
    match id {
        1 => "Raw read error rate",
        2 => "Throughput performance",
        3 => "Spin-up time",
        4 => "Start/stop count",
        5 => "Reallocated sectors count",
        6 => "Read channel margin",
        7 => "Seek error rate",
        8 => "Seek time performance",
        9 => "Power-on hours",
        10 => "Spin retry count",
        11 => "Recalibration retries",
        12 => "Power cycle count",
        13 => "Soft read error rate",
        170 => "Available reserved space",
        171 => "Program fail count",
        172 => "Erase fail count",
        173 => "Wear leveling count",
        174 => "Unexpected power loss count",
        175 => "Power loss protection failure",
        176 => "Erase fail count",
        177 => "Wear leveling count",
        178 => "Used reserved block count",
        179 => "Used reserved block count",
        180 => "Unused reserved block count total",
        181 => "Program fail count total",
        182 => "Erase fail count",
        183 => "Runtime bad block",
        184 => "End-to-end error",
        185 => "Head stability",
        186 => "Induced opacity",
        187 => "Reported uncorrectable errors",
        188 => "Command timeout",
        189 => "High fly writes",
        190 => "Airflow temperature",
        191 => "G-sense error rate",
        192 => "Power-off retract count",
        193 => "Load/unload cycle count",
        194 => "Temperature",
        195 => "Hardware ECC recovered",
        196 => "Reallocation event count",
        197 => "Current pending sector count",
        198 => "Offline uncorrectable sector count",
        199 => "UDMA CRC error count",
        200 => "Multi-zone error rate",
        201 => "Soft read error rate",
        202 => "Data address mark errors",
        203 => "Run out cancel",
        204 => "Soft ECC correction",
        223 => "Load/unload retry count",
        225 => "Load/unload cycle count",
        226 => "Load-in time",
        231 => "SSD life left",
        232 => "Endurance remaining",
        233 => "Media wearout indicator",
        234 => "Uncorrectable errors while writing",
        235 => "POR recovery count",
        241 => "Total LBAs written",
        242 => "Total LBAs read",
        _ => "Vendor specific",
    }
}

pub fn smart_raw_display(id: u8, raw: u64) -> String {
    if id == 194 || id == 190 {
        let current = raw & 0xFF;
        if current <= 100 {
            if id == 194 {
                let minimum = (raw >> 16) & 0xFF;
                let maximum = (raw >> 32) & 0xFF;
                if minimum <= current
                    && current <= maximum
                    && (minimum != 0 || maximum != 0)
                    && maximum <= 100
                {
                    return format!(
                        "{current} °C (min {minimum}, max {maximum})"
                    );
                }
            }
            return format!("{current} °C");
        }
    }
    group_digits(raw)
}

pub fn parse_smart_attributes(smart: &[u8]) -> Vec<SmartAttribute> {
    if smart.len() < 362 {
        return Vec::new();
    }
    let mut attributes = Vec::new();
    for index in 0..30 {
        let start = 2 + index * 12;
        let Some(entry) = smart.get(start..start + 12) else {
            break;
        };
        let id = entry[0];
        if id == 0 {
            continue;
        }
        let raw = read_raw_u64(&entry[5..11]);
        attributes.push(SmartAttribute {
            id,
            name: smart_attribute_name(id),
            value: entry[3],
            worst: entry[4],
            threshold: None,
            pre_fail: entry[1] & 0x01 != 0,
            raw,
            raw_display: smart_raw_display(id, raw),
        });
    }
    attributes
}

pub fn parse_smart_thresholds(data: &[u8]) -> Vec<(u8, u8)> {
    if data.len() < 362 {
        return Vec::new();
    }
    let mut thresholds = Vec::new();
    for index in 0..30 {
        let start = 2 + index * 12;
        let Some(entry) = data.get(start..start + 12) else {
            break;
        };
        if entry[0] != 0 {
            thresholds.push((entry[0], entry[1]));
        }
    }
    thresholds
}

pub fn apply_smart_thresholds(attributes: &mut [SmartAttribute], thresholds: &[(u8, u8)]) {
    for attribute in attributes {
        if let Some((_, threshold)) = thresholds
            .iter()
            .find(|(id, _)| *id == attribute.id)
        {
            attribute.threshold = Some(*threshold);
        }
    }
}

fn attribute_raw(attributes: &[SmartAttribute], id: u8) -> Option<u64> {
    attributes
        .iter()
        .find(|attribute| attribute.id == id)
        .map(|attribute| attribute.raw)
}

fn smart_temperature_c(raw: u64) -> Option<i32> {
    let value = (raw & 0xFF) as i32;
    if (1..=100).contains(&value) {
        Some(value)
    } else {
        None
    }
}

pub(crate) fn build_ata_pass_through_smart(feature: u8) -> Vec<u8> {
    const DATA_LEN: usize = 512;
    let pointer_size = std::mem::size_of::<usize>();
    let offset_field = 20usize.div_ceil(pointer_size) * pointer_size;
    let header_len = offset_field + pointer_size + 16;
    let mut buffer = vec![0u8; header_len + DATA_LEN];
    buffer[0..2].copy_from_slice(&(header_len as u16).to_le_bytes());
    // ATA_FLAGS_DRDY_REQUIRED | ATA_FLAGS_DATA_IN
    buffer[2..4].copy_from_slice(&3u16.to_le_bytes());
    buffer[8..12].copy_from_slice(&(DATA_LEN as u32).to_le_bytes());
    buffer[12..16].copy_from_slice(&10u32.to_le_bytes());
    buffer[offset_field..offset_field + pointer_size]
        .copy_from_slice(&(header_len as usize).to_le_bytes());
    let task = header_len - 8;
    buffer[task] = feature;
    buffer[task + 1] = 0x01;
    buffer[task + 2] = 0x01;
    buffer[task + 3] = 0x4F;
    buffer[task + 4] = 0xC2;
    buffer[task + 5] = 0xA0;
    buffer[task + 6] = 0xB0;
    buffer[task + 7] = 0x00;
    buffer
}

// ---------------------------------------------------------------------------
// NVMe parsing
// ---------------------------------------------------------------------------

pub fn parse_nvme_health(data: &[u8]) -> Option<NvmeHealth> {
    if data.len() < 200 {
        return None;
    }
    let kelvin = read_u16_le(data, 1)?;
    let temperature_c = if (200..=500).contains(&kelvin) {
        Some(kelvin as i32 - 273)
    } else {
        None
    };
    let mut temp_sensors_c = Vec::new();
    for index in 0..8 {
        if let Some(sensor_kelvin) = read_u16_le(data, 200 + index * 2) {
            if (200..=500).contains(&sensor_kelvin) {
                temp_sensors_c.push((index as u8 + 1, sensor_kelvin as i32 - 273));
            }
        }
    }
    Some(NvmeHealth {
        critical_warning: data[0],
        temperature_c,
        available_spare: data[3],
        available_spare_threshold: data[4],
        percentage_used: data[5],
        data_units_read: read_u128_le(data, 32)?,
        data_units_written: read_u128_le(data, 48)?,
        host_read_commands: read_u128_le(data, 64)?,
        host_write_commands: read_u128_le(data, 80)?,
        controller_busy_minutes: read_u128_le(data, 96)?,
        power_cycles: read_u128_le(data, 112)?,
        power_on_hours: read_u128_le(data, 128)?,
        unsafe_shutdowns: read_u128_le(data, 144)?,
        media_errors: read_u128_le(data, 160)?,
        error_log_entries: read_u128_le(data, 176)?,
        warning_temp_minutes: read_u32_le(data, 192)?,
        critical_temp_minutes: read_u32_le(data, 196)?,
        temp_sensors_c,
    })
}

pub fn parse_nvme_identity(data: &[u8]) -> Option<NvmeIdentity> {
    if data.len() < 72 {
        return None;
    }
    let serial = fixed_ascii(data, 4, 20);
    let model = fixed_ascii(data, 24, 40);
    let firmware = fixed_ascii(data, 64, 8);
    if model.is_empty() && serial.is_empty() && firmware.is_empty() {
        return None;
    }
    Some(NvmeIdentity {
        model,
        serial,
        firmware,
    })
}

pub fn critical_warning_text(bits: u8) -> String {
    if bits == 0 {
        return "None".to_string();
    }
    let mut parts = Vec::new();
    if bits & 0x01 != 0 {
        parts.push("available spare below threshold");
    }
    if bits & 0x02 != 0 {
        parts.push("temperature at or above critical threshold");
    }
    if bits & 0x04 != 0 {
        parts.push("reliability degraded");
    }
    if bits & 0x08 != 0 {
        parts.push("read-only mode");
    }
    if bits & 0x10 != 0 {
        parts.push("volatile memory backup failed");
    }
    if bits & 0x20 != 0 {
        parts.push("persistent memory region read-only");
    }
    if bits & 0xC0 != 0 {
        parts.push("reserved warning bit set");
    }
    format!("0x{bits:02X}: {}", parts.join(", "))
}

pub fn nvme_log_rows(health: &NvmeHealth) -> Vec<(&'static str, String)> {
    let mut rows = Vec::new();
    rows.push((
        "Critical warning",
        critical_warning_text(health.critical_warning),
    ));
    rows.push((
        "Composite temperature",
        health
            .temperature_c
            .map_or_else(|| "—".to_string(), |temperature| format!("{temperature} °C")),
    ));
    rows.push((
        "Available spare",
        format!(
            "{}% (threshold {}%)",
            health.available_spare, health.available_spare_threshold
        ),
    ));
    rows.push(("Percentage used", format!("{}%", health.percentage_used)));
    rows.push((
        "Data units read",
        format!(
            "{} ({} data units)",
            format_bytes(nvme_data_units_bytes(health.data_units_read)),
            group_digits_u128(health.data_units_read)
        ),
    ));
    rows.push((
        "Data units written",
        format!(
            "{} ({} data units)",
            format_bytes(nvme_data_units_bytes(health.data_units_written)),
            group_digits_u128(health.data_units_written)
        ),
    ));
    rows.push((
        "Host read commands",
        group_digits_u128(health.host_read_commands),
    ));
    rows.push((
        "Host write commands",
        group_digits_u128(health.host_write_commands),
    ));
    rows.push((
        "Controller busy time",
        format!("{} minutes", group_digits_u128(health.controller_busy_minutes)),
    ));
    rows.push(("Power cycles", group_digits_u128(health.power_cycles)));
    rows.push(("Power-on hours", group_digits_u128(health.power_on_hours)));
    rows.push((
        "Unsafe shutdowns",
        group_digits_u128(health.unsafe_shutdowns),
    ));
    rows.push((
        "Media and data integrity errors",
        group_digits_u128(health.media_errors),
    ));
    rows.push((
        "Error information log entries",
        group_digits_u128(health.error_log_entries),
    ));
    rows.push((
        "Warning temperature time",
        format!("{} min", group_digits(health.warning_temp_minutes as u64)),
    ));
    rows.push((
        "Critical temperature time",
        format!("{} min", group_digits(health.critical_temp_minutes as u64)),
    ));
    if !health.temp_sensors_c.is_empty() {
        let sensors = health
            .temp_sensors_c
            .iter()
            .map(|(sensor, temperature)| format!("S{sensor}: {temperature} °C"))
            .collect::<Vec<_>>()
            .join(", ");
        rows.push(("Temperature sensors", sensors));
    }
    rows
}

// ---------------------------------------------------------------------------
// Health assessment
// ---------------------------------------------------------------------------

pub struct HealthSignals<'a> {
    pub predict_failure: Option<bool>,
    pub attributes: &'a [SmartAttribute],
    pub nvme: Option<&'a NvmeHealth>,
    pub temperature_c: Option<i32>,
    pub temperature_warning_c: Option<i32>,
    pub temperature_critical_c: Option<i32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HealthAssessment {
    pub rating: HealthRating,
    pub summary: String,
    pub notes: Vec<String>,
}

pub fn assess_health(signals: &HealthSignals<'_>) -> HealthAssessment {
    let mut bad: Vec<String> = Vec::new();
    let mut caution: Vec<String> = Vec::new();

    if signals.predict_failure == Some(true) {
        bad.push("S.M.A.R.T. predicts an imminent drive failure.".to_string());
    }

    let mut nvme_temp_warning = false;
    if let Some(nvme) = signals.nvme {
        let warning = nvme.critical_warning;
        if warning & 0x04 != 0 {
            bad.push("NVMe reports degraded reliability.".to_string());
        }
        if warning & 0x08 != 0 {
            bad.push("NVMe is in read-only mode.".to_string());
        }
        if nvme.available_spare == 0 {
            bad.push("Available spare blocks are exhausted.".to_string());
        } else if warning & 0x01 != 0 {
            caution.push(format!(
                "Available spare blocks are below the threshold ({}% left, {}% threshold).",
                nvme.available_spare, nvme.available_spare_threshold
            ));
        } else if nvme.available_spare <= nvme.available_spare_threshold {
            caution.push(format!(
                "Available spare blocks are close to the threshold ({}% left, {}% threshold).",
                nvme.available_spare, nvme.available_spare_threshold
            ));
        }
        if warning & 0x02 != 0 {
            nvme_temp_warning = true;
        }
        if warning & 0x10 != 0 {
            caution.push("The NVMe volatile memory backup failed.".to_string());
        }
        if warning & 0x20 != 0 {
            caution.push("The NVMe persistent memory region is read-only.".to_string());
        }
        if warning & 0xC0 != 0 {
            caution.push(format!(
                "NVMe critical warning has reserved bits set (0x{warning:02X})."
            ));
        }
        if nvme.percentage_used >= 90 {
            caution.push(format!(
                "Endurance used is {}% of the rated life.",
                nvme.percentage_used
            ));
        }
        if nvme.media_errors > 0 {
            caution.push(format!(
                "Media and data integrity errors: {}.",
                group_digits_u128(nvme.media_errors)
            ));
        }
    }

    let raw_of = |id: u8| {
        signals
            .attributes
            .iter()
            .find(|attribute| attribute.id == id)
            .map(|attribute| attribute.raw)
            .unwrap_or(0)
    };
    let checks: [(u8, &str); 9] = [
        (5, "Reallocated sectors"),
        (196, "Reallocation events"),
        (197, "Current pending sectors"),
        (198, "Offline uncorrectable sectors"),
        (187, "Reported uncorrectable errors"),
        (188, "Command timeouts"),
        (184, "End-to-end errors"),
        (183, "Runtime bad blocks"),
        (10, "Spin retry count"),
    ];
    for (id, label) in checks {
        let raw = raw_of(id);
        if raw == 0 {
            continue;
        }
        if id == 196 && raw_of(5) > 0 {
            continue;
        }
        caution.push(format!("{label}: {}.", group_digits(raw)));
    }
    let crc_errors = raw_of(199);
    if crc_errors > 0 {
        caution.push(format!(
            "UDMA CRC errors: {} (check the SATA cable or port).",
            group_digits(crc_errors)
        ));
    }
    for attribute in signals.attributes {
        if attribute.pre_fail {
            if let Some(threshold) = attribute.threshold {
                if attribute.value <= threshold {
                    bad.push(format!(
                        "{} (ID {}) normalized value {} is at or below its threshold {}.",
                        attribute.name, attribute.id, attribute.value, threshold
                    ));
                }
            }
        }
    }

    let mut temp_note_added = false;
    if let Some(temperature) = signals.temperature_c {
        if let Some(critical) = plausible_limit(signals.temperature_critical_c) {
            if temperature >= critical {
                caution.push(format!(
                    "Temperature {temperature} °C reached the critical limit ({critical} °C)."
                ));
                temp_note_added = true;
            }
        }
        if !temp_note_added {
            if let Some(warning) = plausible_limit(signals.temperature_warning_c) {
                if temperature >= warning {
                    caution.push(format!(
                        "Temperature {temperature} °C reached the warning limit ({warning} °C)."
                    ));
                    temp_note_added = true;
                }
            }
        }
    }
    if nvme_temp_warning && !temp_note_added {
        caution.push("NVMe reports a critical temperature warning.".to_string());
    }

    let has_data = signals.predict_failure.is_some()
        || signals.nvme.is_some()
        || !signals.attributes.is_empty();
    if !has_data {
        return HealthAssessment {
            rating: HealthRating::Unknown,
            summary: "No health data was returned by this drive.".to_string(),
            notes: Vec::new(),
        };
    }
    if !bad.is_empty() {
        let mut notes = bad;
        notes.extend(caution);
        return HealthAssessment {
            rating: HealthRating::Bad,
            summary: "A critical health indicator was reported.".to_string(),
            notes,
        };
    }
    if !caution.is_empty() {
        return HealthAssessment {
            rating: HealthRating::Caution,
            summary: "One or more warning indicators were found.".to_string(),
            notes: caution,
        };
    }
    let summary = if signals.predict_failure == Some(false) {
        "No failure predicted and no warning indicators found."
    } else {
        "No warning indicators found."
    };
    HealthAssessment {
        rating: HealthRating::Good,
        summary: summary.to_string(),
        notes: Vec::new(),
    }
}

pub fn health_data_hint(is_nvme: bool, is_usb: bool, is_admin: bool) -> String {
    if is_nvme {
        if is_admin {
            "This NVMe controller did not return its health log.".to_string()
        } else {
            "The NVMe health log could not be read. Run Ferrite as administrator to retry; some controllers still do not expose it.".to_string()
        }
    } else if is_usb {
        if is_admin {
            "This USB drive did not return S.M.A.R.T. data through its bridge. Some bridges do not pass it through.".to_string()
        } else {
            "USB bridges often pass S.M.A.R.T. data only to elevated tools. Run Ferrite as administrator to retry; some bridges do not support it at all.".to_string()
        }
    } else if is_admin {
        "This drive did not return S.M.A.R.T. data. RAID, virtual, and some controller drivers do not pass it through.".to_string()
    } else {
        "This drive did not return S.M.A.R.T. data. Run Ferrite as administrator to retry.".to_string()
    }
}

// ---------------------------------------------------------------------------
// Copyable reports
// ---------------------------------------------------------------------------

pub fn disk_report_text(disk: &DiskInfo) -> String {
    let mut lines = Vec::new();
    lines.push(format!("Disk {}: {}", disk.number, disk.model));
    lines.push(format!("Health: {}", disk.health.label()));
    lines.push(format!("Health detail: {}", disk.health_summary));
    for note in &disk.health_notes {
        lines.push(format!("  - {note}"));
    }
    if disk.health == HealthRating::Unknown {
        if let Some(hint) = &disk.health_hint {
            lines.push(format!("  {hint}"));
        }
    }
    lines.push(format!("Interface: {}", disk.bus));
    lines.push(format!("Media type: {}", disk.media.label()));
    if let Some(capacity) = disk.capacity_bytes {
        lines.push(format!(
            "Capacity: {} ({capacity} bytes)",
            format_bytes(capacity)
        ));
    }
    if !disk.drive_letters.is_empty() {
        lines.push(format!("Drive letters: {}", disk.drive_letters.join(", ")));
    }
    if !disk.serial.is_empty() {
        lines.push(format!("Serial number: {}", disk.serial));
    }
    if !disk.firmware.is_empty() {
        lines.push(format!("Firmware: {}", disk.firmware));
    }
    if let Some(temperature) = disk.temperature_c {
        lines.push(format!("Temperature: {temperature} °C"));
    }
    if let Some(life) = disk.life_remaining_percent {
        lines.push(format!("Life remaining: {life}%"));
    }
    if let Some(hours) = disk.power_on_hours {
        lines.push(format!("Power-on hours: {}", group_digits(hours)));
    }
    if let Some(cycles) = disk.power_cycles {
        lines.push(format!("Power cycles: {}", group_digits(cycles)));
    }
    if let Some(bytes) = disk.host_reads_bytes {
        lines.push(format!("Host reads: {}", format_bytes(bytes)));
    }
    if let Some(bytes) = disk.host_writes_bytes {
        lines.push(format!("Host writes: {}", format_bytes(bytes)));
    }
    if !disk.smart_attributes.is_empty() {
        lines.push("S.M.A.R.T. attributes:".to_string());
        lines.push(format!(
            "{:<4} {:<32} {:>7} {:>5} {:>9} Raw",
            "ID", "Attribute", "Current", "Worst", "Threshold"
        ));
        for attribute in &disk.smart_attributes {
            let threshold = attribute
                .threshold
                .map_or_else(|| "—".to_string(), |value| value.to_string());
            lines.push(format!(
                "{:<4} {:<32} {:>7} {:>5} {:>9} {}",
                attribute.id,
                attribute.name,
                attribute.value,
                attribute.worst,
                threshold,
                attribute.raw_display
            ));
        }
    }
    if let Some(nvme) = &disk.nvme {
        lines.push("NVMe health log:".to_string());
        for (label, value) in nvme_log_rows(nvme) {
            lines.push(format!("  {label}: {value}"));
        }
    }
    lines.join("\n")
}

pub fn all_disks_report_text(disks: &[DiskInfo]) -> String {
    if disks.is_empty() {
        return "No drives were found.".to_string();
    }
    disks
        .iter()
        .map(disk_report_text)
        .collect::<Vec<_>>()
        .join("\n\n")
}

// ---------------------------------------------------------------------------
// Volume maintenance: defragmentation (HDD) and TRIM (SSD)
// ---------------------------------------------------------------------------

/// A drive maintenance operation Ferrite can start through Windows `defrag.exe`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VolumeAction {
    /// Traditional defragmentation for hard disk drives.
    Defragment,
    /// TRIM (retrim) for solid-state drives.
    Trim,
}

impl VolumeAction {
    pub fn label(self) -> &'static str {
        match self {
            VolumeAction::Defragment => "Defragment",
            VolumeAction::Trim => "Trim",
        }
    }

    /// The only `defrag.exe` operation switch used for this action.
    fn operation_switch(self) -> &'static str {
        match self {
            VolumeAction::Defragment => "/D",
            VolumeAction::Trim => "/L",
        }
    }

    /// Progress text shown while the operation runs.
    pub fn progress_label(self, letter: &str) -> String {
        match self {
            VolumeAction::Defragment => format!("Defragmenting {letter}…"),
            VolumeAction::Trim => format!("Trimming {letter}…"),
        }
    }

    /// Verb used in messages, such as "defragment" or "trim".
    fn verb(self) -> &'static str {
        match self {
            VolumeAction::Defragment => "defragment",
            VolumeAction::Trim => "trim",
        }
    }
}

/// The maintenance action that fits a drive, based on its reported media type.
///
/// Hard disk drives are defragmented. Solid-state drives are trimmed. USB and
/// SD drives, and drives whose media type Windows does not report, get none.
pub fn volume_action(disk: &DiskInfo) -> Option<VolumeAction> {
    if action_allowed(disk.bus, disk.media, VolumeAction::Defragment) {
        Some(VolumeAction::Defragment)
    } else if action_allowed(disk.bus, disk.media, VolumeAction::Trim) {
        Some(VolumeAction::Trim)
    } else {
        None
    }
}

/// True when `action` is the right job for a drive with this bus label and
/// media type. USB and SD drives are always left out.
pub fn action_allowed(bus: &str, media: MediaKind, action: VolumeAction) -> bool {
    if matches!(bus, "USB" | "SD") {
        return false;
    }
    matches!(
        (action, media),
        (VolumeAction::Defragment, MediaKind::Hdd) | (VolumeAction::Trim, MediaKind::Ssd)
    )
}

/// Media type from a drive's bus code and seek-penalty flag.
pub fn media_kind(bus_code: i32, seek_penalty: Option<bool>) -> MediaKind {
    if bus_code == BUS_NVME {
        MediaKind::Ssd
    } else {
        match seek_penalty {
            Some(true) => MediaKind::Hdd,
            Some(false) => MediaKind::Ssd,
            None => MediaKind::Unknown,
        }
    }
}

/// Windows' TRIM switch for NTFS, from the `DisableDeleteNotification`
/// registry value. A missing value uses the Windows default, which allows TRIM.
pub fn trim_allowed(registry_value: Option<u32>) -> bool {
    match registry_value {
        Some(value) => value == 0,
        None => true,
    }
}

/// Why [`volume_action`] returned `None` for this drive.
pub fn volume_action_hint(disk: &DiskInfo) -> &'static str {
    if matches!(disk.bus, "USB" | "SD") {
        "USB and SD drives are not changed from Ferrite. Use Optimize Drives to check them."
    } else {
        "Windows did not report whether this drive is an SSD or an HDD, so Ferrite cannot pick a safe job for it. Use Optimize Drives instead."
    }
}

/// Accept only one ASCII drive letter followed by a colon, like `C:`.
pub fn normalize_drive_letter(text: &str) -> Option<String> {
    let trimmed = text.trim();
    let mut chars = trimmed.chars();
    let letter = chars.next()?;
    if !letter.is_ascii_alphabetic() || chars.next()? != ':' || chars.next().is_some() {
        return None;
    }
    Some(format!("{}:", letter.to_ascii_uppercase()))
}

/// Fixed `defrag.exe` arguments for one volume and action.
///
/// The switches are fixed: the operation, progress output, and verbose
/// output. Returns `None` for an invalid drive letter.
pub fn defrag_args(letter: &str, action: VolumeAction) -> Option<Vec<String>> {
    let letter = normalize_drive_letter(letter)?;
    Some(vec![
        letter,
        action.operation_switch().to_string(),
        "/U".to_string(),
        "/V".to_string(),
    ])
}

/// Exact command line shown in the UI and the confirmation dialog.
pub fn defrag_command_preview(letter: &str, action: VolumeAction) -> Option<String> {
    defrag_args(letter, action).map(|args| format!("defrag.exe {}", args.join(" ")))
}

/// Final result of a defrag or TRIM run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiskMaintenanceOutcome {
    pub letter: String,
    pub action: VolumeAction,
    pub success: bool,
    pub cancelled: bool,
    pub exit_code: Option<i32>,
    pub summary: String,
}

impl DiskMaintenanceOutcome {
    fn failure(letter: &str, action: VolumeAction, message: impl Into<String>) -> Self {
        Self {
            letter: letter.to_string(),
            action,
            success: false,
            cancelled: false,
            exit_code: None,
            summary: message.into(),
        }
    }
}

/// Build the final result for a finished `defrag.exe` run.
pub fn maintenance_outcome(
    letter: &str,
    action: VolumeAction,
    cancelled: bool,
    exit_code: Option<i32>,
) -> DiskMaintenanceOutcome {
    let letter = normalize_drive_letter(letter).unwrap_or_else(|| letter.to_string());
    let (success, summary) = if cancelled {
        (
            false,
            match action {
                VolumeAction::Defragment => format!("Defragmentation of {letter} was stopped."),
                VolumeAction::Trim => format!("TRIM of {letter} was stopped."),
            },
        )
    } else {
        match exit_code {
            Some(0) => (
                true,
                match action {
                    VolumeAction::Defragment => format!("Defragmentation finished on {letter}."),
                    VolumeAction::Trim => format!("TRIM finished on {letter}."),
                },
            ),
            Some(code) => (
                false,
                format!(
                    "defrag.exe exited with code {code} while working on {letter}. Read the output for details."
                ),
            ),
            None => (
                false,
                format!("defrag.exe ended without an exit code while working on {letter}."),
            ),
        }
    };
    DiskMaintenanceOutcome {
        letter,
        action,
        success,
        cancelled,
        exit_code,
        summary,
    }
}

/// Messages streamed from a running `defrag.exe` job.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiskMaintenanceEvent {
    /// One line of command output. `overwrite` replaces the previous line
    /// when the tool used a carriage return for in-place progress.
    Output { text: String, overwrite: bool },
    /// The job reached a final state. Sent exactly once.
    Finished(DiskMaintenanceOutcome),
}

// ---------------------------------------------------------------------------
// Windows device access
// ---------------------------------------------------------------------------

#[cfg(windows)]
pub fn scan_disks() -> Vec<DiskInfo> {
    win::scan_disks()
}

/// Run `defrag.exe` for one volume and stream its output through `tx`.
///
/// The caller runs this on a background thread. `cancel` stops the child
/// process tree. `pid` receives the child process ID while it runs, so the
/// UI can stop it when Ferrite closes. Only fixed arguments built by
/// [`defrag_args`] are used, after the drive letter is checked again against
/// the scanned disk and its media type.
#[cfg(windows)]
pub fn run_volume_maintenance(
    letter: &str,
    disk_number: u32,
    action: VolumeAction,
    tx: &std::sync::mpsc::Sender<DiskMaintenanceEvent>,
    cancel: &std::sync::atomic::AtomicBool,
    pid: &std::sync::atomic::AtomicU32,
) {
    win::run_volume_maintenance(letter, disk_number, action, tx, cancel, pid)
}

/// End a running `defrag.exe` process tree by PID (used when Ferrite closes).
#[cfg(windows)]
pub fn stop_volume_maintenance(pid: u32) {
    win::stop_defrag_process(pid)
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::collections::HashMap;
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
    use std::thread;
    use std::time::{Duration, Instant};

    use crate::diagnostics::{spawn_console_reader, terminate_process_tree, ConsoleLine};
    use crate::winutil;
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY};
    use winreg::RegKey;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE};
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, GetLogicalDriveStringsW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ,
        FILE_SHARE_WRITE, IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, OPEN_EXISTING,
    };
    use windows::Win32::Storage::IscsiDisc::IOCTL_ATA_PASS_THROUGH;
    use windows::Win32::System::IO::DeviceIoControl;
    use windows::Win32::System::Ioctl::{
        IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, IOCTL_STORAGE_PREDICT_FAILURE,
        IOCTL_STORAGE_QUERY_PROPERTY, PropertyStandardQuery, ProtocolTypeNvme,
        StorageDeviceProperty, StorageDeviceProtocolSpecificProperty,
        StorageDeviceSeekPenaltyProperty, StorageDeviceTemperatureProperty,
    };

    struct DeviceHandle(HANDLE);

    impl Drop for DeviceHandle {
        fn drop(&mut self) {
            // SAFETY: this wrapper only holds a handle returned by CreateFileW
            // that is not closed anywhere else.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    fn open_device(path: &str, access: u32) -> Option<DeviceHandle> {
        let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: `wide` is a null-terminated UTF-16 string that outlives the
        // call; the returned handle is owned by `DeviceHandle` and closed on drop.
        let handle = unsafe {
            CreateFileW(
                PCWSTR(wide.as_ptr()),
                access,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            )
        }
        .ok()?;
        Some(DeviceHandle(handle))
    }

    fn ioctl(
        handle: &DeviceHandle,
        code: u32,
        input: &[u8],
        output: &mut [u8],
    ) -> Result<u32, windows::core::Error> {
        let mut returned = 0u32;
        let in_ptr = if input.is_empty() {
            None
        } else {
            Some(input.as_ptr().cast())
        };
        let out_ptr = if output.is_empty() {
            None
        } else {
            Some(output.as_mut_ptr().cast())
        };
        // SAFETY: the handle is open for the duration of the call; `input` and
        // `output` are valid slices for the lengths passed, and `returned` is a
        // valid out pointer. Pointers are not retained after the call.
        let result = unsafe {
            DeviceIoControl(
                handle.0,
                code,
                in_ptr,
                input.len() as u32,
                out_ptr,
                output.len() as u32,
                Some(&mut returned),
                None,
            )
        };
        result.map(|()| returned)
    }

    fn ioctl_in_place(
        handle: &DeviceHandle,
        code: u32,
        buffer: &mut [u8],
    ) -> Result<u32, windows::core::Error> {
        let mut returned = 0u32;
        let length = buffer.len() as u32;
        // SAFETY: `buffer` is a valid writable allocation passed as the
        // documented in/out buffer for this IOCTL. The raw pointers are only
        // used for the duration of the call and no references alias them.
        let result = unsafe {
            DeviceIoControl(
                handle.0,
                code,
                Some(buffer.as_ptr().cast()),
                length,
                Some(buffer.as_mut_ptr().cast()),
                length,
                Some(&mut returned),
                None,
            )
        };
        result.map(|()| returned)
    }

    fn storage_query(property_id: i32) -> [u8; 12] {
        let mut input = [0u8; 12];
        input[0..4].copy_from_slice(&property_id.to_le_bytes());
        input[4..8].copy_from_slice(&PropertyStandardQuery.0.to_le_bytes());
        input
    }

    fn query_device_descriptor(handle: &DeviceHandle) -> Option<DeviceDescriptor> {
        let input = storage_query(StorageDeviceProperty.0);
        let mut output = vec![0u8; 4096];
        let returned = ioctl(handle, IOCTL_STORAGE_QUERY_PROPERTY, &input, &mut output).ok()? as usize;
        if returned > output.len() {
            return None;
        }
        parse_device_descriptor(&output[..returned])
    }

    fn query_disk_capacity(handle: &DeviceHandle) -> Option<u64> {
        let mut output = vec![0u8; 128];
        let returned = ioctl(handle, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, &[], &mut output).ok()? as usize;
        if returned > output.len() {
            return None;
        }
        parse_disk_size(&output[..returned])
    }

    fn query_seek_penalty(handle: &DeviceHandle) -> Option<bool> {
        let input = storage_query(StorageDeviceSeekPenaltyProperty.0);
        let mut output = [0u8; 32];
        let returned = ioctl(handle, IOCTL_STORAGE_QUERY_PROPERTY, &input, &mut output).ok()? as usize;
        if returned < 9 {
            return None;
        }
        Some(output[8] != 0)
    }

    fn query_temperature(handle: &DeviceHandle) -> Option<TemperatureReading> {
        let input = storage_query(StorageDeviceTemperatureProperty.0);
        let mut output = vec![0u8; 512];
        let returned = ioctl(handle, IOCTL_STORAGE_QUERY_PROPERTY, &input, &mut output).ok()? as usize;
        if returned > output.len() {
            return None;
        }
        parse_temperature_descriptor(&output[..returned])
    }

    fn query_nvme_protocol(
        handle: &DeviceHandle,
        data_type: u32,
        request_value: u32,
        data_length: usize,
    ) -> Option<Vec<u8>> {
        // STORAGE_PROPERTY_QUERY.AdditionalParameters starts at byte 8 and is
        // followed by STORAGE_PROTOCOL_SPECIFIC_DATA (40 bytes). The same
        // buffer is used for input and output, as Microsoft documents.
        let mut buffer = vec![0u8; 48 + data_length];
        buffer[0..4].copy_from_slice(&StorageDeviceProtocolSpecificProperty.0.to_le_bytes());
        buffer[4..8].copy_from_slice(&PropertyStandardQuery.0.to_le_bytes());
        buffer[8..12].copy_from_slice(&ProtocolTypeNvme.0.to_le_bytes());
        buffer[12..16].copy_from_slice(&data_type.to_le_bytes());
        buffer[16..20].copy_from_slice(&request_value.to_le_bytes());
        buffer[24..28].copy_from_slice(&40u32.to_le_bytes());
        buffer[28..32].copy_from_slice(&(data_length as u32).to_le_bytes());
        let returned = ioctl_in_place(handle, IOCTL_STORAGE_QUERY_PROPERTY, &mut buffer).ok()? as usize;
        if returned > buffer.len() {
            return None;
        }
        parse_nvme_protocol_result(&buffer[..returned], data_length)
    }

    struct PredictResult {
        predicts_failure: bool,
        smart_data: Option<Vec<u8>>,
    }

    fn query_predict_failure(handle: &DeviceHandle) -> Option<PredictResult> {
        let input = vec![0u8; 516];
        let mut output = vec![0u8; 516];
        let returned = ioctl(handle, IOCTL_STORAGE_PREDICT_FAILURE, &input, &mut output).ok()? as usize;
        if returned < 4 {
            return None;
        }
        let predicts_failure = read_u32_le(&output[..returned], 0)? != 0;
        let smart_data = if returned >= 516 {
            Some(output[4..516].to_vec())
        } else {
            None
        };
        Some(PredictResult {
            predicts_failure,
            smart_data,
        })
    }

    fn ata_read_smart(handle: &DeviceHandle, feature: u8) -> Option<Vec<u8>> {
        let mut buffer = build_ata_pass_through_smart(feature);
        let header_len = buffer.len().checked_sub(512)?;
        ioctl_in_place(handle, IOCTL_ATA_PASS_THROUGH, &mut buffer).ok()?;
        // The ATA status register is CurrentTaskFile[6], the second-to-last
        // byte of the header area. Bit 0 is ERR.
        let status = *buffer.get(header_len.checked_sub(2)?)?;
        if status & 0x01 != 0 {
            return None;
        }
        Some(buffer[header_len..].to_vec())
    }

    fn ensure_smart_via_ata(path: &str, attributes: &mut Vec<SmartAttribute>) {
        let Some(handle) = open_device(path, GENERIC_READ.0 | GENERIC_WRITE.0) else {
            return;
        };
        if attributes.is_empty() {
            if let Some(raw) = ata_read_smart(&handle, 0xD0) {
                *attributes = parse_smart_attributes(&raw);
            }
        }
        if !attributes.is_empty() {
            if let Some(raw) = ata_read_smart(&handle, 0xD1) {
                let thresholds = parse_smart_thresholds(&raw);
                apply_smart_thresholds(attributes, &thresholds);
            }
        }
    }

    fn volume_letters_by_disk() -> HashMap<u32, Vec<String>> {
        let mut map: HashMap<u32, Vec<String>> = HashMap::new();
        let mut buffer = [0u16; 1024];
        // SAFETY: `buffer` is a valid writable slice for the call; the API
        // writes null-terminated UTF-16 strings into it and returns the count.
        let length = unsafe { GetLogicalDriveStringsW(Some(&mut buffer)) } as usize;
        let length = length.min(buffer.len());
        for chunk in buffer[..length]
            .split(|unit| *unit == 0)
            .filter(|chunk| !chunk.is_empty())
        {
            let root = String::from_utf16_lossy(chunk);
            let letter = root.trim_end_matches('\\');
            if letter.is_empty() {
                continue;
            }
            let device_path = format!(r"\\.\{letter}");
            let Some(handle) = open_device(&device_path, 0) else {
                continue;
            };
            let input = [0u8; 8];
            let mut output = vec![0u8; 1024];
            let Ok(returned) =
                ioctl(&handle, IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, &input, &mut output)
            else {
                continue;
            };
            let returned = returned as usize;
            if returned > output.len() {
                continue;
            }
            for disk in parse_volume_disk_numbers(&output[..returned]) {
                let entry = map.entry(disk).or_default();
                let label = letter.to_string();
                if !entry.contains(&label) {
                    entry.push(label);
                }
            }
        }
        for letters in map.values_mut() {
            letters.sort();
        }
        map
    }

    fn saturate_u128(value: u128) -> u64 {
        u64::try_from(value).unwrap_or(u64::MAX)
    }

    fn combine_model(vendor: &str, product: &str, number: u32) -> String {
        match (vendor.is_empty(), product.is_empty()) {
            (false, false) => format!("{vendor} {product}"),
            (true, false) => product.to_string(),
            (false, true) => vendor.to_string(),
            (true, true) => format!("Disk {number}"),
        }
    }

    fn scan_disk(
        number: u32,
        volume_map: &HashMap<u32, Vec<String>>,
        is_admin: bool,
    ) -> Option<DiskInfo> {
        let path = format!(r"\\.\PhysicalDrive{number}");
        let handle = open_device(&path, 0)?;
        let descriptor = query_device_descriptor(&handle)?;

        let capacity_bytes = query_disk_capacity(&handle);
        let seek_penalty = query_seek_penalty(&handle);
        let temperature_reading = query_temperature(&handle);

        let is_nvme = descriptor.bus_code == BUS_NVME;
        let is_usb = descriptor.bus_code == BUS_USB;
        let mut model = combine_model(&descriptor.vendor, &descriptor.product, number);
        let mut serial = descriptor.serial.clone();
        let mut firmware = descriptor.revision.clone();
        let media = media_kind(descriptor.bus_code, seek_penalty);

        let mut attributes: Vec<SmartAttribute> = Vec::new();
        let mut predict_failure = None;
        let mut nvme_health: Option<NvmeHealth> = None;

        if is_nvme {
            if let Some(raw) = query_nvme_protocol(
                &handle,
                NVME_DATA_TYPE_IDENTIFY,
                NVME_IDENTIFY_CNS_CONTROLLER,
                4096,
            ) {
                if let Some(identity) = parse_nvme_identity(&raw) {
                    if !identity.model.is_empty() {
                        model = identity.model;
                    }
                    if !identity.serial.is_empty() {
                        serial = identity.serial;
                    }
                    if !identity.firmware.is_empty() {
                        firmware = identity.firmware;
                    }
                }
            }
            if let Some(raw) = query_nvme_protocol(
                &handle,
                NVME_DATA_TYPE_LOG_PAGE,
                NVME_LOG_PAGE_HEALTH_INFO,
                512,
            ) {
                nvme_health = parse_nvme_health(&raw);
            }
        } else {
            if let Some(result) = query_predict_failure(&handle) {
                predict_failure = Some(result.predicts_failure);
                if let Some(raw) = result.smart_data {
                    attributes = parse_smart_attributes(&raw);
                }
            }
            if is_admin {
                ensure_smart_via_ata(&path, &mut attributes);
            }
        }

        let mut temperature_c = temperature_reading
            .as_ref()
            .and_then(|reading| reading.current_c);
        let temperature_warning_c = temperature_reading
            .as_ref()
            .and_then(|reading| reading.warning_c);
        let temperature_critical_c = temperature_reading
            .as_ref()
            .and_then(|reading| reading.critical_c);
        let mut life_remaining_percent = None;
        let mut host_reads_bytes = None;
        let mut host_writes_bytes = None;

        let (power_on_hours, power_cycles) = if let Some(nvme) = &nvme_health {
            if let Some(temperature) = nvme.temperature_c {
                temperature_c = Some(temperature);
            }
            life_remaining_percent = Some(100u8.saturating_sub(nvme.percentage_used));
            host_reads_bytes = Some(nvme_data_units_bytes(nvme.data_units_read));
            host_writes_bytes = Some(nvme_data_units_bytes(nvme.data_units_written));
            (
                Some(saturate_u128(nvme.power_on_hours)),
                Some(saturate_u128(nvme.power_cycles)),
            )
        } else {
            if temperature_c.is_none() {
                temperature_c = attribute_raw(&attributes, 194)
                    .and_then(smart_temperature_c)
                    .or_else(|| attribute_raw(&attributes, 190).and_then(smart_temperature_c));
            }
            (
                attribute_raw(&attributes, 9),
                attribute_raw(&attributes, 12),
            )
        };

        let assessment = assess_health(&HealthSignals {
            predict_failure,
            attributes: &attributes,
            nvme: nvme_health.as_ref(),
            temperature_c,
            temperature_warning_c,
            temperature_critical_c,
        });
        let health_hint = if assessment.rating == HealthRating::Unknown {
            Some(health_data_hint(is_nvme, is_usb, is_admin))
        } else {
            None
        };

        Some(DiskInfo {
            number,
            model,
            serial,
            firmware,
            bus: bus_label(descriptor.bus_code),
            capacity_bytes,
            media,
            drive_letters: volume_map.get(&number).cloned().unwrap_or_default(),
            temperature_c,
            temperature_warning_c,
            temperature_critical_c,
            health: assessment.rating,
            health_summary: assessment.summary,
            health_notes: assessment.notes,
            health_hint,
            predict_failure,
            power_on_hours,
            power_cycles,
            life_remaining_percent,
            host_reads_bytes,
            host_writes_bytes,
            smart_attributes: attributes,
            nvme: nvme_health,
        })
    }

    pub(super) fn scan_disks() -> Vec<DiskInfo> {
        let is_admin = crate::winutil::is_elevated();
        let volume_map = volume_letters_by_disk();
        let mut disks = Vec::new();
        let mut misses_after_found = 0u32;
        for number in 0..32u32 {
            match scan_disk(number, &volume_map, is_admin) {
                Some(disk) => {
                    misses_after_found = 0;
                    disks.push(disk);
                }
                None => {
                    if !disks.is_empty() {
                        misses_after_found += 1;
                        if misses_after_found >= 4 {
                            break;
                        }
                    }
                }
            }
        }
        disks.sort_by_key(|disk| disk.number);
        disks
    }

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const READER_GRACE: Duration = Duration::from_millis(1_200);

    /// Run `defrag.exe` for one volume and stream its output through `tx`.
    pub(super) fn run_volume_maintenance(
        letter: &str,
        disk_number: u32,
        action: VolumeAction,
        tx: &Sender<DiskMaintenanceEvent>,
        cancel: &AtomicBool,
        pid: &AtomicU32,
    ) {
        let finish = |outcome: DiskMaintenanceOutcome| {
            let _ = tx.send(DiskMaintenanceEvent::Finished(outcome));
        };
        let Some(letter) = normalize_drive_letter(letter) else {
            finish(DiskMaintenanceOutcome::failure(
                letter,
                action,
                "The drive letter is not valid. Refresh the drive list and try again.",
            ));
            return;
        };
        if !winutil::is_elevated() {
            finish(DiskMaintenanceOutcome::failure(
                &letter,
                action,
                "Administrator rights are required. Restart Ferrite as administrator and try again.",
            ));
            return;
        }
        let Some(args) = defrag_args(&letter, action) else {
            finish(DiskMaintenanceOutcome::failure(
                &letter,
                action,
                "The drive letter is not valid. Refresh the drive list and try again.",
            ));
            return;
        };
        if let Err(message) = verify_target(&letter, disk_number, action) {
            finish(DiskMaintenanceOutcome::failure(&letter, action, message));
            return;
        }
        if action == VolumeAction::Trim {
            match trim_enabled_in_windows() {
                Ok(true) => {}
                Ok(false) => {
                    finish(DiskMaintenanceOutcome::failure(
                        &letter,
                        action,
                        "TRIM is turned off in Windows (delete notifications are disabled), so Trim would not reach the drive. To turn it on, run fsutil behavior set DisableDeleteNotify 0 in an administrator terminal, then try again.",
                    ));
                    return;
                }
                Err(message) => {
                    finish(DiskMaintenanceOutcome::failure(&letter, action, message));
                    return;
                }
            }
        }
        let program = winutil::system32_dir().join("defrag.exe");
        if !program.is_file() {
            finish(DiskMaintenanceOutcome::failure(
                &letter,
                action,
                format!("Could not find defrag.exe at {}.", program.display()),
            ));
            return;
        }
        let mut command = Command::new(&program);
        command
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW);
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(error) => {
                finish(DiskMaintenanceOutcome::failure(
                    &letter,
                    action,
                    format!("Could not start defrag.exe: {error}"),
                ));
                return;
            }
        };

        pid.store(child.id(), Ordering::Relaxed);
        let (line_tx, line_rx) = mpsc::channel::<ConsoleLine>();
        let (done_tx, done_rx) = mpsc::channel::<()>();
        spawn_console_reader(child.stdout.take(), line_tx.clone(), done_tx.clone());
        spawn_console_reader(child.stderr.take(), line_tx.clone(), done_tx.clone());
        drop(line_tx);
        drop(done_tx);

        let mut cancelled = false;
        let mut exit_status = None;
        loop {
            forward_maintenance_lines(&line_rx, tx);
            if cancel.load(Ordering::Relaxed) {
                cancelled = true;
                terminate_process_tree(&mut child);
                break;
            }
            match child.try_wait() {
                Ok(Some(status)) => {
                    exit_status = Some(status);
                    break;
                }
                Ok(None) => thread::sleep(Duration::from_millis(60)),
                Err(error) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    pid.store(0, Ordering::Relaxed);
                    finish(DiskMaintenanceOutcome::failure(
                        &letter,
                        action,
                        format!("Failed while waiting for defrag.exe: {error}"),
                    ));
                    return;
                }
            }
        }

        // The child has ended or was stopped, so clear the PID before the
        // close handler could ever see a reused process ID.
        pid.store(0, Ordering::Relaxed);

        // Give both pipe readers a short grace period to deliver the final
        // lines. If a descendant kept a pipe open, stop waiting.
        let deadline = Instant::now() + READER_GRACE;
        let mut readers_done = 0usize;
        while readers_done < 2 {
            forward_maintenance_lines(&line_rx, tx);
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            let wait = (deadline - now).min(Duration::from_millis(100));
            match done_rx.recv_timeout(wait) {
                Ok(()) => readers_done += 1,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        forward_maintenance_lines(&line_rx, tx);

        let outcome = if cancelled {
            maintenance_outcome(&letter, action, true, None)
        } else {
            maintenance_outcome(
                &letter,
                action,
                false,
                exit_status.and_then(|status| status.code()),
            )
        };
        finish(outcome);
    }

    fn forward_maintenance_lines(line_rx: &Receiver<ConsoleLine>, tx: &Sender<DiskMaintenanceEvent>) {
        while let Ok(line) = line_rx.try_recv() {
            let _ = tx.send(DiskMaintenanceEvent::Output {
                text: line.text,
                overwrite: line.overwrite,
            });
        }
    }

    /// Re-check the volume right before running `defrag.exe`: the drive letter
    /// must still belong to the scanned disk, and its reported bus and media
    /// type must still match the action.
    fn verify_target(letter: &str, disk_number: u32, action: VolumeAction) -> Result<(), String> {
        let volume_map = volume_letters_by_disk();
        let on_disk = volume_map
            .get(&disk_number)
            .is_some_and(|letters| {
                letters
                    .iter()
                    .any(|entry| entry.eq_ignore_ascii_case(letter))
            });
        if !on_disk {
            return Err(format!(
                "Windows no longer lists {letter} on Disk {disk_number}. Refresh the drive list and check the drive again."
            ));
        }
        let path = format!(r"\\.\PhysicalDrive{disk_number}");
        let unreadable = || {
            format!(
                "Could not read Disk {disk_number} before starting. Refresh the drive list and try again."
            )
        };
        let handle = open_device(&path, 0).ok_or_else(unreadable)?;
        let descriptor = query_device_descriptor(&handle).ok_or_else(unreadable)?;
        let media = media_kind(descriptor.bus_code, query_seek_penalty(&handle));
        if !action_allowed(bus_label(descriptor.bus_code), media, action) {
            return Err(format!(
                "Windows no longer reports {letter} on Disk {disk_number} as a drive that Ferrite can {}. Refresh the drive list and check the drive again.",
                action.verb()
            ));
        }
        Ok(())
    }

    /// Read Windows' TRIM switch without changing it.
    fn trim_enabled_in_windows() -> Result<bool, String> {
        let key = RegKey::predef(HKEY_LOCAL_MACHINE)
            .open_subkey_with_flags(
                r"SYSTEM\CurrentControlSet\Control\FileSystem",
                KEY_READ | KEY_WOW64_64KEY,
            )
            .map_err(|error| format!("Could not read the Windows TRIM setting: {error}"))?;
        let value = match key.get_value::<u32, _>("DisableDeleteNotification") {
            Ok(value) => Some(value),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => {
                return Err(format!("Could not read the Windows TRIM setting: {error}"));
            }
        };
        Ok(trim_allowed(value))
    }

    /// End a running `defrag.exe` process tree by PID when Ferrite closes.
    pub(super) fn stop_defrag_process(pid: u32) {
        if pid == 0 {
            return;
        }
        let pid_text = pid.to_string();
        let _ = Command::new(winutil::system32_dir().join("taskkill.exe"))
            .args(["/PID", pid_text.as_str(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }
}

// ---------------------------------------------------------------------------
// Health history
// ---------------------------------------------------------------------------

/// Maximum history points kept for one drive.
pub const MAX_DISK_HISTORY_POINTS: usize = 200;
const MAX_DISK_HISTORY_DRIVES: usize = 32;
const MAX_HISTORY_MODEL_CHARS: usize = 120;

/// One saved reading for a drive. Optional fields are `None` when the drive
/// or Windows did not report that value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiskHistoryPoint {
    /// Unix time in seconds (UTC).
    pub timestamp: u64,
    pub temperature_c: Option<i32>,
    pub health: HealthRating,
    pub life_remaining_percent: Option<u8>,
    pub power_on_hours: Option<u64>,
    pub reallocated_sectors: Option<u64>,
    pub pending_sectors: Option<u64>,
    pub uncorrectable_sectors: Option<u64>,
    pub crc_errors: Option<u64>,
    pub nvme_percentage_used: Option<u8>,
    pub nvme_available_spare: Option<u8>,
    pub nvme_media_errors: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiskHistoryEntry {
    pub disk_number: u32,
    pub model: String,
    /// Oldest first, at most `MAX_DISK_HISTORY_POINTS`.
    pub points: Vec<DiskHistoryPoint>,
}

fn history_text(value: &str, max_chars: usize) -> String {
    let words: Vec<&str> = value.split_whitespace().collect();
    words.join(" ").chars().take(max_chars).collect()
}

fn smart_raw(disk: &DiskInfo, id: u8) -> Option<u64> {
    disk.smart_attributes
        .iter()
        .find(|attribute| attribute.id == id)
        .map(|attribute| attribute.raw)
}

/// Build one history reading from a live drive scan.
pub fn history_point(timestamp: u64, disk: &DiskInfo) -> DiskHistoryPoint {
    let nvme = disk.nvme.as_ref();
    DiskHistoryPoint {
        timestamp,
        temperature_c: disk.temperature_c,
        health: disk.health,
        life_remaining_percent: disk.life_remaining_percent,
        power_on_hours: disk.power_on_hours,
        reallocated_sectors: smart_raw(disk, 5),
        pending_sectors: smart_raw(disk, 197),
        uncorrectable_sectors: smart_raw(disk, 198),
        crc_errors: smart_raw(disk, 199),
        nvme_percentage_used: nvme.map(|health| health.percentage_used),
        nvme_available_spare: nvme.map(|health| health.available_spare),
        nvme_media_errors: nvme.map(|health| health.media_errors.min(u64::MAX as u128) as u64),
    }
}

fn normalize_points(mut points: Vec<DiskHistoryPoint>) -> Vec<DiskHistoryPoint> {
    points.retain(|point| point.timestamp > 0);
    points.sort_by_key(|point| point.timestamp);
    // Keep the last reading when two points share the same second.
    let mut deduped: Vec<DiskHistoryPoint> = Vec::with_capacity(points.len());
    for point in points {
        if deduped.last().is_some_and(|last| last.timestamp == point.timestamp) {
            deduped.pop();
        }
        deduped.push(point);
    }
    if deduped.len() > MAX_DISK_HISTORY_POINTS {
        deduped.drain(0..deduped.len() - MAX_DISK_HISTORY_POINTS);
    }
    deduped
}

/// Append one reading per drive. Keeps at most 200 points per drive, newest
/// last, and replaces a point with the same timestamp.
pub fn record_disk_snapshot(history: &mut Vec<DiskHistoryEntry>, disks: &[DiskInfo], timestamp: u64) {
    if timestamp == 0 {
        return;
    }
    for disk in disks {
        let model = history_text(&disk.model, MAX_HISTORY_MODEL_CHARS);
        let point = history_point(timestamp, disk);
        if let Some(entry) = history
            .iter_mut()
            .find(|entry| entry.disk_number == disk.number)
        {
            entry.model = model;
            entry.points.push(point);
            entry.points = normalize_points(std::mem::take(&mut entry.points));
        } else {
            history.push(DiskHistoryEntry {
                disk_number: disk.number,
                model,
                points: vec![point],
            });
        }
    }
    history.sort_by_key(|entry| entry.disk_number);
    if history.len() > MAX_DISK_HISTORY_DRIVES {
        history.truncate(MAX_DISK_HISTORY_DRIVES);
    }
}

/// Saved history for one drive number.
pub fn history_for_disk(history: &[DiskHistoryEntry], disk_number: u32) -> Option<&DiskHistoryEntry> {
    history.iter().find(|entry| entry.disk_number == disk_number)
}

fn health_token(health: HealthRating) -> &'static str {
    match health {
        HealthRating::Good => "good",
        HealthRating::Caution => "caution",
        HealthRating::Bad => "bad",
        HealthRating::Unknown => "unknown",
    }
}

fn parse_health_token(value: Option<&serde_json::Value>) -> HealthRating {
    match value.and_then(serde_json::Value::as_str).unwrap_or("") {
        "good" => HealthRating::Good,
        "caution" => HealthRating::Caution,
        "bad" => HealthRating::Bad,
        _ => HealthRating::Unknown,
    }
}

fn point_json(point: &DiskHistoryPoint) -> serde_json::Value {
    serde_json::json!({
        "timestamp": point.timestamp,
        "temperature_c": point.temperature_c,
        "health": health_token(point.health),
        "life_remaining_percent": point.life_remaining_percent,
        "power_on_hours": point.power_on_hours,
        "reallocated_sectors": point.reallocated_sectors,
        "pending_sectors": point.pending_sectors,
        "uncorrectable_sectors": point.uncorrectable_sectors,
        "crc_errors": point.crc_errors,
        "nvme_percentage_used": point.nvme_percentage_used,
        "nvme_available_spare": point.nvme_available_spare,
        "nvme_media_errors": point.nvme_media_errors,
    })
}

/// Serialize disk health history.
pub fn encode_disk_history(history: &[DiskHistoryEntry]) -> String {
    let drives: Vec<serde_json::Value> = history
        .iter()
        .map(|entry| {
            serde_json::json!({
                "disk_number": entry.disk_number,
                "model": entry.model,
                "points": entry.points.iter().map(point_json).collect::<Vec<_>>(),
            })
        })
        .collect();
    let mut text = serde_json::to_string_pretty(&serde_json::json!({
        "version": 1,
        "drives": drives,
    }))
    .unwrap_or_else(|_| "{}".to_string());
    text.push('\n');
    text
}

/// Parse saved disk history. Returns `None` when the root is not an object.
pub fn parse_disk_history(text: &str) -> Option<Vec<DiskHistoryEntry>> {
    let value: serde_json::Value =
        serde_json::from_str(text.trim().trim_start_matches('\u{feff}')).ok()?;
    let object = value.as_object()?;
    let drives = object.get("drives")?.as_array()?;
    let mut history: Vec<DiskHistoryEntry> = Vec::new();
    for drive in drives {
        let Some(drive) = drive.as_object() else {
            continue;
        };
        let Some(disk_number) = drive.get("disk_number").and_then(serde_json::Value::as_u64) else {
            continue;
        };
        let Ok(disk_number) = u32::try_from(disk_number) else {
            continue;
        };
        let model = history_text(
            drive.get("model").and_then(serde_json::Value::as_str).unwrap_or(""),
            MAX_HISTORY_MODEL_CHARS,
        );
        let Some(items) = drive.get("points").and_then(serde_json::Value::as_array) else {
            continue;
        };
        let mut points = Vec::new();
        for item in items {
            let Some(item) = item.as_object() else {
                continue;
            };
            let Some(timestamp) = item.get("timestamp").and_then(serde_json::Value::as_u64) else {
                continue;
            };
            let small = |name: &str| -> Option<u8> {
                let value = item.get(name)?.as_u64()?;
                u8::try_from(value).ok()
            };
            let temperature = item
                .get("temperature_c")
                .and_then(serde_json::Value::as_i64)
                .filter(|value| (-60..=200).contains(value))
                .map(|value| value as i32);
            points.push(DiskHistoryPoint {
                timestamp,
                temperature_c: temperature,
                health: parse_health_token(item.get("health")),
                life_remaining_percent: small("life_remaining_percent").filter(|value| *value <= 100),
                power_on_hours: item.get("power_on_hours").and_then(serde_json::Value::as_u64),
                reallocated_sectors: item.get("reallocated_sectors").and_then(serde_json::Value::as_u64),
                pending_sectors: item.get("pending_sectors").and_then(serde_json::Value::as_u64),
                uncorrectable_sectors: item.get("uncorrectable_sectors").and_then(serde_json::Value::as_u64),
                crc_errors: item.get("crc_errors").and_then(serde_json::Value::as_u64),
                nvme_percentage_used: small("nvme_percentage_used").filter(|value| *value <= 100),
                nvme_available_spare: small("nvme_available_spare").filter(|value| *value <= 100),
                nvme_media_errors: item.get("nvme_media_errors").and_then(serde_json::Value::as_u64),
            });
        }
        let points = normalize_points(points);
        if points.is_empty() {
            continue;
        }
        if let Some(existing) = history.iter_mut().find(|entry| entry.disk_number == disk_number) {
            existing.model = model;
            let mut combined = std::mem::take(&mut existing.points);
            combined.extend(points);
            existing.points = normalize_points(combined);
        } else {
            history.push(DiskHistoryEntry {
                disk_number,
                model,
                points,
            });
        }
    }
    history.sort_by_key(|entry| entry.disk_number);
    history.truncate(MAX_DISK_HISTORY_DRIVES);
    Some(history)
}

/// Local path for disk health history.
#[cfg(windows)]
pub fn default_history_path() -> Result<std::path::PathBuf, String> {
    crate::winutil::local_app_data_dir()
        .map(|base| base.join("Ferrite").join("disk-history.json"))
        .ok_or_else(|| "Could not find the local app data folder for drive history.".to_string())
}

/// Load drive history. A missing file means no saved readings.
pub fn load_disk_history(path: &std::path::Path) -> Result<Vec<DiskHistoryEntry>, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => parse_disk_history(&text).ok_or_else(|| {
            format!(
                "The saved drive history in {} could not be read. New scans will start a new history.",
                path.display()
            )
        }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(format!(
            "Could not read the saved drive history in {}: {error}",
            path.display()
        )),
    }
}

/// Save drive history, replacing the previous file.
pub fn save_disk_history(path: &std::path::Path, history: &[DiskHistoryEntry]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| {
            format!(
                "Could not create the folder for drive history ({}): {error}",
                parent.display()
            )
        })?;
    }
    let temp = path.with_extension(format!("json.{}.tmp", std::process::id()));
    if let Err(error) = std::fs::write(&temp, encode_disk_history(history)) {
        let _ = std::fs::remove_file(&temp);
        return Err(format!(
            "Could not write drive history to {}: {error}",
            temp.display()
        ));
    }
    std::fs::rename(&temp, path).map_err(|error| {
        let _ = std::fs::remove_file(&temp);
        format!(
            "Could not update drive history in {}: {error}",
            path.display()
        )
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiskHistoryMetric {
    Temperature,
    Health,
    LifeRemaining,
    ReallocatedSectors,
    PendingSectors,
    UncorrectableSectors,
    CrcErrors,
    NvmePercentageUsed,
    NvmeAvailableSpare,
    NvmeMediaErrors,
    PowerOnHours,
}

impl DiskHistoryMetric {
    pub const ALL: [DiskHistoryMetric; 11] = [
        DiskHistoryMetric::Temperature,
        DiskHistoryMetric::Health,
        DiskHistoryMetric::LifeRemaining,
        DiskHistoryMetric::ReallocatedSectors,
        DiskHistoryMetric::PendingSectors,
        DiskHistoryMetric::UncorrectableSectors,
        DiskHistoryMetric::CrcErrors,
        DiskHistoryMetric::NvmePercentageUsed,
        DiskHistoryMetric::NvmeAvailableSpare,
        DiskHistoryMetric::NvmeMediaErrors,
        DiskHistoryMetric::PowerOnHours,
    ];

    pub fn label(self) -> &'static str {
        match self {
            DiskHistoryMetric::Temperature => "Temperature",
            DiskHistoryMetric::Health => "Health rating",
            DiskHistoryMetric::LifeRemaining => "Life remaining",
            DiskHistoryMetric::ReallocatedSectors => "Reallocated sectors",
            DiskHistoryMetric::PendingSectors => "Pending sectors",
            DiskHistoryMetric::UncorrectableSectors => "Uncorrectable sectors",
            DiskHistoryMetric::CrcErrors => "CRC errors",
            DiskHistoryMetric::NvmePercentageUsed => "NVMe lifetime used",
            DiskHistoryMetric::NvmeAvailableSpare => "NVMe available spare",
            DiskHistoryMetric::NvmeMediaErrors => "NVMe media errors",
            DiskHistoryMetric::PowerOnHours => "Power-on hours",
        }
    }

    pub fn value(self, point: &DiskHistoryPoint) -> Option<f64> {
        let number = |value: Option<u64>| value.map(|value| value as f64);
        let small = |value: Option<u8>| value.map(f64::from);
        match self {
            DiskHistoryMetric::Temperature => point.temperature_c.map(f64::from),
            DiskHistoryMetric::Health => match point.health {
                HealthRating::Bad => Some(0.0),
                HealthRating::Caution => Some(1.0),
                HealthRating::Good => Some(2.0),
                HealthRating::Unknown => None,
            },
            DiskHistoryMetric::LifeRemaining => small(point.life_remaining_percent),
            DiskHistoryMetric::ReallocatedSectors => number(point.reallocated_sectors),
            DiskHistoryMetric::PendingSectors => number(point.pending_sectors),
            DiskHistoryMetric::UncorrectableSectors => number(point.uncorrectable_sectors),
            DiskHistoryMetric::CrcErrors => number(point.crc_errors),
            DiskHistoryMetric::NvmePercentageUsed => small(point.nvme_percentage_used),
            DiskHistoryMetric::NvmeAvailableSpare => small(point.nvme_available_spare),
            DiskHistoryMetric::NvmeMediaErrors => number(point.nvme_media_errors),
            DiskHistoryMetric::PowerOnHours => number(point.power_on_hours),
        }
    }

    pub fn has_data(self, points: &[DiskHistoryPoint]) -> bool {
        points.iter().any(|point| self.value(point).is_some())
    }

    /// Human-readable value with its unit.
    pub fn format_value(self, value: f64) -> String {
        match self {
            DiskHistoryMetric::Health => match value.round() as i32 {
                2 => "Good".to_string(),
                1 => "Caution".to_string(),
                0 => "Bad".to_string(),
                _ => "Unknown".to_string(),
            },
            DiskHistoryMetric::Temperature => format!("{} °C", value.round() as i64),
            DiskHistoryMetric::LifeRemaining | DiskHistoryMetric::NvmePercentageUsed | DiskHistoryMetric::NvmeAvailableSpare => {
                format!("{}%", value.round() as i64)
            }
            DiskHistoryMetric::PowerOnHours => format!("{} h", value.round() as u64),
            _ => format!("{}", value.round() as u64),
        }
    }
}

/// Summary of one metric over a drive's saved points.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DiskHistoryStats {
    pub count: usize,
    pub latest: Option<f64>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub average: Option<f64>,
}

pub fn metric_stats(points: &[DiskHistoryPoint], metric: DiskHistoryMetric) -> DiskHistoryStats {
    let values: Vec<f64> = points
        .iter()
        .filter_map(|point| metric.value(point))
        .collect();
    if values.is_empty() {
        return DiskHistoryStats::default();
    }
    let mut min = f64::INFINITY;
    let mut max = f64::NEG_INFINITY;
    let mut sum = 0.0;
    for value in &values {
        min = min.min(*value);
        max = max.max(*value);
        sum += *value;
    }
    DiskHistoryStats {
        count: values.len(),
        latest: values.last().copied(),
        min: Some(min),
        max: Some(max),
        average: Some(sum / values.len() as f64),
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn put_u16(bytes: &mut [u8], offset: usize, value: u16) {
        bytes[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
    }

    fn put_u32(bytes: &mut [u8], offset: usize, value: u32) {
        bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn sample_smart() -> Vec<u8> {
        let mut data = vec![0u8; 512];
        put_u16(&mut data, 0, 0x0010);
        let mut push = |slot: usize, id: u8, value: u8, worst: u8, raw: [u8; 6]| {
            let start = 2 + slot * 12;
            data[start] = id;
            data[start + 1..start + 3].copy_from_slice(&0x0032u16.to_le_bytes());
            data[start + 3] = value;
            data[start + 4] = worst;
            data[start + 5..start + 11].copy_from_slice(&raw);
        };
        push(0, 9, 100, 100, [0x39, 0x30, 0, 0, 0, 0]); // 12,345 hours
        push(1, 194, 64, 52, [0x1E, 0x00, 0x14, 0x00, 0x3C, 0x00]);
        push(2, 5, 100, 100, [0x02, 0, 0, 0, 0, 0]); // 2 reallocated sectors
        push(3, 199, 100, 100, [0x07, 0, 0, 0, 0, 0]); // 7 CRC errors
        drop(push);
        data
    }

    fn sample_nvme_log() -> Vec<u8> {
        let mut data = vec![0u8; 512];
        data[0] = 0;
        put_u16(&mut data, 1, 307); // 34 C
        data[3] = 100;
        data[4] = 10;
        data[5] = 12;
        let units_read: u128 = 1_048_576;
        let units_written: u128 = 4_096;
        data[32..48].copy_from_slice(&units_read.to_le_bytes());
        data[48..64].copy_from_slice(&units_written.to_le_bytes());
        data[64..80].copy_from_slice(&1_234_567u128.to_le_bytes());
        data[96..112].copy_from_slice(&1234u128.to_le_bytes());
        data[112..128].copy_from_slice(&42u128.to_le_bytes());
        data[128..144].copy_from_slice(&(12_345u128).to_le_bytes());
        data[144..160].copy_from_slice(&(3u128).to_le_bytes());
        data[160..176].copy_from_slice(&(0u128).to_le_bytes());
        data[192..196].copy_from_slice(&3u32.to_le_bytes());
        data[196..200].copy_from_slice(&1u32.to_le_bytes());
        put_u16(&mut data, 202, 309); // sensor 2: 36 C, sensor 1 left empty
        data
    }

    fn sample_disk() -> DiskInfo {
        DiskInfo {
            number: 1,
            model: "Demo SSD 500GB".to_string(),
            serial: "DEMO-SERIAL-01".to_string(),
            firmware: "DEMO0001".to_string(),
            bus: "SATA",
            capacity_bytes: Some(512_000_000_000),
            media: MediaKind::Ssd,
            drive_letters: vec!["E:".to_string()],
            temperature_c: Some(35),
            temperature_warning_c: Some(70),
            temperature_critical_c: None,
            health: HealthRating::Caution,
            health_summary: "One or more warning indicators were found.".to_string(),
            health_notes: Vec::new(),
            health_hint: None,
            predict_failure: Some(false),
            power_on_hours: Some(12_345),
            power_cycles: Some(678),
            life_remaining_percent: None,
            host_reads_bytes: None,
            host_writes_bytes: None,
            smart_attributes: parse_smart_attributes(&sample_smart()),
            nvme: None,
        }
    }

    #[test]
    fn formats_grouped_numbers() {
        assert_eq!(group_digits(0), "0");
        assert_eq!(group_digits(999), "999");
        assert_eq!(group_digits(1_000), "1,000");
        assert_eq!(group_digits(12_345), "12,345");
        assert_eq!(group_digits(1_234_567), "1,234,567");
        assert_eq!(group_digits(98_765), "98,765");
        assert_eq!(group_digits_u128(1_234_567_890), "1,234,567,890");
    }

    #[test]
    fn maps_known_bus_types() {
        assert_eq!(bus_label(7), "USB");
        assert_eq!(bus_label(11), "SATA");
        assert_eq!(bus_label(17), "NVMe");
        assert_eq!(bus_label(8), "RAID");
        assert_eq!(bus_label(99), "Unknown");
    }

    #[test]
    fn parses_device_descriptor_strings_and_offsets() {
        let mut data = vec![0u8; 256];
        put_u32(&mut data, 4, 200);
        data[8] = 0;
        data[9] = 0;
        data[10] = 1;
        data[11] = 1;
        put_u32(&mut data, 12, 0); // empty vendor must be ignored
        put_u32(&mut data, 16, 80);
        put_u32(&mut data, 20, 100);
        put_u32(&mut data, 24, 120);
        put_u32(&mut data, 28, 17);
        data[80..100].copy_from_slice(b"Demo NVMe SSD 1TB X\0");
        data[100..108].copy_from_slice(b"DEMO0001");
        data[120..134].copy_from_slice(b"DEMO-SERIAL-01");
        let parsed = parse_device_descriptor(&data).expect("descriptor");
        assert_eq!(parsed.vendor, "");
        // Reading past a missing NUL stays inside the buffer and stops at the
        // next NUL byte.
        assert_eq!(parsed.product, "Demo NVMe SSD 1TB X");
        assert_eq!(parsed.revision, "DEMO0001");
        assert_eq!(parsed.serial, "DEMO-SERIAL-01");
        assert_eq!(parsed.bus_code, 17);
        assert!(parse_device_descriptor(&data[..20]).is_none());
    }

    #[test]
    fn parses_disk_size_from_geometry_buffer() {
        let mut data = vec![0u8; 56];
        data[24..32].copy_from_slice(&1_000_204_886_016i64.to_le_bytes());
        assert_eq!(parse_disk_size(&data), Some(1_000_204_886_016));
        data[24..32].copy_from_slice(&0i64.to_le_bytes());
        assert_eq!(parse_disk_size(&data), None);
        assert_eq!(parse_disk_size(&data[..12]), None);
    }

    #[test]
    fn parses_temperature_descriptor_with_limits() {
        let mut data = vec![0u8; 40];
        put_u32(&mut data, 0, 40);
        put_u32(&mut data, 4, 40);
        put_u16(&mut data, 8, 90);
        put_u16(&mut data, 10, 83);
        put_u16(&mut data, 12, 1);
        put_u16(&mut data, 24, 0);
        put_u16(&mut data, 26, 34);
        put_u16(&mut data, 28, 83);
        put_u16(&mut data, 30, 0);
        let parsed = parse_temperature_descriptor(&data).expect("temperature");
        assert_eq!(parsed.current_c, Some(34));
        assert_eq!(parsed.warning_c, Some(83));
        assert_eq!(parsed.critical_c, Some(90));

        // Unspecified limits use the -32768 sentinel and the over-threshold value.
        let mut data = vec![0u8; 40];
        put_u16(&mut data, 8, 0x8000);
        put_u16(&mut data, 10, 0x8000);
        put_u16(&mut data, 12, 1);
        put_u16(&mut data, 24, 0);
        put_u16(&mut data, 26, 23);
        put_u16(&mut data, 28, 70);
        let parsed = parse_temperature_descriptor(&data).expect("temperature");
        assert_eq!(parsed.current_c, Some(23));
        assert_eq!(parsed.warning_c, Some(70));
        assert_eq!(parsed.critical_c, None);
        assert!(parse_temperature_descriptor(&data[..12]).is_none());
    }

    #[test]
    fn parses_volume_disk_extents() {
        let mut data = vec![0u8; 32];
        put_u32(&mut data, 0, 1);
        put_u32(&mut data, 8, 3);
        assert_eq!(parse_volume_disk_numbers(&data), vec![3]);
        put_u32(&mut data, 0, 5); // more extents than bytes: clamp
        assert_eq!(parse_volume_disk_numbers(&data), vec![3]);
        assert!(parse_volume_disk_numbers(&data[..4]).is_empty());
    }

    #[test]
    fn parses_smart_attributes_and_thresholds() {
        let attributes = parse_smart_attributes(&sample_smart());
        assert_eq!(attributes.len(), 4);
        let hours = &attributes[0];
        assert_eq!(hours.id, 9);
        assert_eq!(hours.name, "Power-on hours");
        assert_eq!(hours.value, 100);
        assert_eq!(hours.worst, 100);
        assert_eq!(hours.raw, 12_345);
        assert_eq!(hours.raw_display, "12,345");
        assert_eq!(hours.threshold, None);

        let temp = &attributes[1];
        assert_eq!(temp.id, 194);
        assert_eq!(temp.raw_display, "30 °C (min 20, max 60)");
        assert_eq!(attributes[2].raw_display, "2");
        assert_eq!(attributes[3].raw_display, "7");
        assert!(parse_smart_attributes(&sample_smart()[..100]).is_empty());

        let mut threshold_data = vec![0u8; 512];
        put_u16(&mut threshold_data, 0, 0x0010);
        threshold_data[2] = 5;
        threshold_data[3] = 10;
        threshold_data[14] = 194;
        threshold_data[15] = 0;
        let thresholds = parse_smart_thresholds(&threshold_data);
        assert_eq!(thresholds, vec![(5, 10), (194, 0)]);
        let mut attributes = attributes;
        apply_smart_thresholds(&mut attributes, &thresholds);
        assert_eq!(attributes[2].threshold, Some(10));
        assert_eq!(attributes[0].threshold, None);
        assert_eq!(attributes[1].threshold, Some(0));
    }

    #[test]
    fn formats_temperature_attribute_variants() {
        assert_eq!(smart_raw_display(194, 0x0017), "23 °C");
        assert_eq!(smart_raw_display(194, 0x0037_000F_0017), "23 °C (min 15, max 55)");
        assert_eq!(smart_raw_display(190, 0x15), "21 °C");
        assert_eq!(smart_raw_display(194, 0xFF), "255"); // implausible: show raw number
        assert_eq!(smart_raw_display(5, 1_234), "1,234");
    }

    #[test]
    fn builds_ata_pass_through_smart_header() {
        let buffer = build_ata_pass_through_smart(0xD0);
        let pointer_size = std::mem::size_of::<usize>();
        let header_len = buffer.len() - 512;
        assert_eq!(u16::from_le_bytes([buffer[0], buffer[1]]) as usize, header_len);
        assert_eq!(u16::from_le_bytes([buffer[2], buffer[3]]), 3);
        assert_eq!(u32::from_le_bytes(buffer[8..12].try_into().unwrap_or_default()), 512);
        let offset_field = 20usize.div_ceil(pointer_size) * pointer_size;
        let offset_bytes = &buffer[offset_field..offset_field + pointer_size];
        assert_eq!(offset_bytes[0] as usize, header_len);
        assert!(offset_bytes[1..].iter().all(|byte| *byte == 0));
        let task = &buffer[header_len - 8..header_len];
        assert_eq!(task, &[0xD0, 0x01, 0x01, 0x4F, 0xC2, 0xA0, 0xB0, 0x00]);
        let thresholds = build_ata_pass_through_smart(0xD1);
        assert_eq!(thresholds[header_len - 8], 0xD1);
    }

    #[test]
    fn parses_nvme_health_log() {
        let health = parse_nvme_health(&sample_nvme_log()).expect("nvme health");
        assert_eq!(health.critical_warning, 0);
        assert_eq!(health.temperature_c, Some(34));
        assert_eq!(health.available_spare, 100);
        assert_eq!(health.available_spare_threshold, 10);
        assert_eq!(health.percentage_used, 12);
        assert_eq!(health.data_units_read, 1_048_576);
        assert_eq!(health.data_units_written, 4_096);
        assert_eq!(health.host_read_commands, 1_234_567);
        assert_eq!(health.controller_busy_minutes, 1234);
        assert_eq!(health.power_cycles, 42);
        assert_eq!(health.power_on_hours, 12_345);
        assert_eq!(health.unsafe_shutdowns, 3);
        assert_eq!(health.media_errors, 0);
        assert_eq!(health.warning_temp_minutes, 3);
        assert_eq!(health.critical_temp_minutes, 1);
        assert_eq!(health.temp_sensors_c, vec![(2, 36)]);
        assert_eq!(nvme_data_units_bytes(1_048_576), 536_870_912_000);
        assert_eq!(nvme_data_units_bytes(u128::MAX), u64::MAX);
        assert!(parse_nvme_health(&[0u8; 64]).is_none());
    }

    #[test]
    fn parses_nvme_identity_and_protocol_result() {
        let mut identify = vec![b' '; 4096];
        identify[4..15].copy_from_slice(b"DEMO0000001");
        identify[24..43].copy_from_slice(b"Demo NVMe SSD 1TB X");
        identify[64..72].copy_from_slice(b"DEMO0001");
        let identity = parse_nvme_identity(&identify).expect("identity");
        assert_eq!(identity.model, "Demo NVMe SSD 1TB X");
        assert_eq!(identity.serial, "DEMO0000001");
        assert_eq!(identity.firmware, "DEMO0001");
        assert!(parse_nvme_identity(&[0u8; 32]).is_none());

        let payload = vec![0xABu8; 512];
        let mut result = vec![0u8; 48 + 512];
        put_u32(&mut result, 0, 48);
        put_u32(&mut result, 4, 48);
        put_u32(&mut result, 8, 3);
        put_u32(&mut result, 12, 2);
        put_u32(&mut result, 16, 2);
        put_u32(&mut result, 24, 40);
        put_u32(&mut result, 28, 512);
        result[48..].copy_from_slice(&payload);
        assert_eq!(parse_nvme_protocol_result(&result, 512), Some(payload));

        let mut bad = result.clone();
        put_u32(&mut bad, 0, 99);
        assert!(parse_nvme_protocol_result(&bad, 512).is_none());
        let mut bad = result.clone();
        put_u32(&mut bad, 24, 8);
        assert!(parse_nvme_protocol_result(&bad, 512).is_none());
        let mut bad = result.clone();
        put_u32(&mut bad, 28, 4096);
        assert!(parse_nvme_protocol_result(&bad, 512).is_none());
        assert!(parse_nvme_protocol_result(&result, 4096).is_none());
        assert!(parse_nvme_protocol_result(&result[..20], 512).is_none());
    }

    #[test]
    fn formats_nvme_log_rows() {
        let health = parse_nvme_health(&sample_nvme_log()).expect("nvme health");
        let rows = nvme_log_rows(&health);
        let find = |label: &str| {
            rows.iter()
                .find(|(name, _)| *name == label)
                .map(|(_, value)| value.clone())
        };
        assert_eq!(find("Critical warning").as_deref(), Some("None"));
        assert_eq!(find("Composite temperature").as_deref(), Some("34 °C"));
        assert_eq!(find("Available spare").as_deref(), Some("100% (threshold 10%)"));
        assert_eq!(find("Percentage used").as_deref(), Some("12%"));
        assert_eq!(
            find("Data units read").as_deref(),
            Some("500 GB (1,048,576 data units)")
        );
        assert_eq!(find("Power-on hours").as_deref(), Some("12,345"));
        assert_eq!(find("Temperature sensors").as_deref(), Some("S2: 36 °C"));
        assert_eq!(critical_warning_text(0), "None");
        let warning = critical_warning_text(0x07);
        assert!(warning.contains("reliability degraded"));
        assert!(warning.contains("available spare"));
    }

    fn base_signals<'a>(
        attributes: &'a [SmartAttribute],
        nvme: Option<&'a NvmeHealth>,
    ) -> HealthSignals<'a> {
        HealthSignals {
            predict_failure: None,
            attributes,
            nvme,
            temperature_c: None,
            temperature_warning_c: None,
            temperature_critical_c: None,
        }
    }

    #[test]
    fn assesses_health_unknown_and_good_sata() {
        let signals = base_signals(&[], None);
        let result = assess_health(&signals);
        assert_eq!(result.rating, HealthRating::Unknown);
        assert!(result.notes.is_empty());

        let mut signals = base_signals(&[], None);
        signals.predict_failure = Some(false);
        let result = assess_health(&signals);
        assert_eq!(result.rating, HealthRating::Good);
        assert!(result.summary.contains("No failure predicted"));

        let mut signals = base_signals(&[], None);
        signals.predict_failure = Some(true);
        let result = assess_health(&signals);
        assert_eq!(result.rating, HealthRating::Bad);
        assert!(result.notes.iter().any(|note| note.contains("imminent")));
    }

    #[test]
    fn assesses_health_from_smart_attributes() {
        let mut attributes = parse_smart_attributes(&sample_smart());
        // Only the reallocated-sector and CRC attributes trigger warnings.
        let signals = HealthSignals {
            predict_failure: Some(false),
            attributes: &attributes,
            nvme: None,
            temperature_c: Some(30),
            temperature_warning_c: Some(70),
            temperature_critical_c: None,
        };
        let result = assess_health(&signals);
        assert_eq!(result.rating, HealthRating::Caution);
        assert!(result.notes.iter().any(|note| note.contains("Reallocated sectors: 2")));
        assert!(result.notes.iter().any(|note| note.contains("UDMA CRC errors: 7")));
        assert!(!result.notes.iter().any(|note| note.contains("Reallocation events")));

        // A pending sector is a warning, not a failure prediction.
        attributes.push(SmartAttribute {
            id: 197,
            name: smart_attribute_name(197),
            value: 100,
            worst: 100,
            threshold: None,
            pre_fail: true,
            raw: 8,
            raw_display: "8".to_string(),
        });
        let result = assess_health(&HealthSignals {
            predict_failure: Some(false),
            attributes: &attributes[4..],
            nvme: None,
            temperature_c: None,
            temperature_warning_c: None,
            temperature_critical_c: None,
        });
        assert_eq!(result.rating, HealthRating::Caution);
        assert_eq!(result.notes, vec!["Current pending sectors: 8.".to_string()]);
    }

    #[test]
    fn assesses_health_nvme_and_temperature_limits() {
        let base = parse_nvme_health(&sample_nvme_log()).expect("nvme health");
        let signals = base_signals(&[], Some(&base));
        let result = assess_health(&signals);
        assert_eq!(result.rating, HealthRating::Good);

        let mut degraded = base.clone();
        degraded.critical_warning = 0x04;
        let result = assess_health(&HealthSignals {
            predict_failure: None,
            attributes: &[],
            nvme: Some(&degraded),
            temperature_c: Some(34),
            temperature_warning_c: Some(83),
            temperature_critical_c: Some(90),
        });
        assert_eq!(result.rating, HealthRating::Bad);
        assert!(result.notes.iter().any(|note| note.contains("degraded reliability")));

        // Exhausted spare blocks are Bad even when the warning bit is also set.
        let mut exhausted = base.clone();
        exhausted.available_spare = 0;
        exhausted.critical_warning = 0x01;
        let result = assess_health(&HealthSignals {
            predict_failure: None,
            attributes: &[],
            nvme: Some(&exhausted),
            temperature_c: None,
            temperature_warning_c: None,
            temperature_critical_c: None,
        });
        assert_eq!(result.rating, HealthRating::Bad);
        assert!(result.notes.iter().any(|note| note.contains("spare blocks are exhausted")));
        assert!(!result.notes.iter().any(|note| note.contains("below the threshold")));

        let mut worn = base.clone();
        worn.percentage_used = 100;
        worn.media_errors = 3;
        let result = assess_health(&HealthSignals {
            predict_failure: None,
            attributes: &[],
            nvme: Some(&worn),
            temperature_c: Some(34),
            temperature_warning_c: Some(83),
            temperature_critical_c: Some(90),
        });
        assert_eq!(result.rating, HealthRating::Caution);
        assert!(result.notes.iter().any(|note| note.contains("Endurance used is 100%")));
        assert!(result.notes.iter().any(|note| note.contains("Media and data integrity errors: 3")));

        // Temperature warnings come from the drive's own limits.
        let result = assess_health(&HealthSignals {
            predict_failure: Some(false),
            attributes: &[],
            nvme: None,
            temperature_c: Some(85),
            temperature_warning_c: Some(83),
            temperature_critical_c: Some(90),
        });
        assert_eq!(result.rating, HealthRating::Caution);
        assert!(result.notes.iter().any(|note| note.contains("warning limit (83 °C)")));

        let result = assess_health(&HealthSignals {
            predict_failure: Some(false),
            attributes: &[],
            nvme: None,
            temperature_c: Some(91),
            temperature_warning_c: Some(83),
            temperature_critical_c: Some(90),
        });
        assert_eq!(result.rating, HealthRating::Caution);
        assert_eq!(result.notes.len(), 1);
        assert!(result.notes[0].contains("critical limit (90 °C)"));

        // A pre-failure attribute at or below its threshold is a critical failure indicator.
        let threshold_attrs = vec![SmartAttribute {
            id: 5,
            name: smart_attribute_name(5),
            value: 10,
            worst: 10,
            threshold: Some(10),
            pre_fail: true,
            raw: 0,
            raw_display: "0".to_string(),
        }];
        let result = assess_health(&HealthSignals {
            predict_failure: Some(false),
            attributes: &threshold_attrs,
            nvme: None,
            temperature_c: None,
            temperature_warning_c: None,
            temperature_critical_c: None,
        });
        assert_eq!(result.rating, HealthRating::Bad);
        assert!(result.notes.iter().any(|note| note.contains("threshold 10")));
        let advisory_attrs = vec![SmartAttribute {
            pre_fail: false,
            ..threshold_attrs[0].clone()
        }];
        let result = assess_health(&HealthSignals {
            predict_failure: Some(false),
            attributes: &advisory_attrs,
            nvme: None,
            temperature_c: None,
            temperature_warning_c: None,
            temperature_critical_c: None,
        });
        assert_eq!(result.rating, HealthRating::Good);

        // Sentinel limits from the driver are ignored.
        let result = assess_health(&HealthSignals {
            predict_failure: Some(false),
            attributes: &[],
            nvme: None,
            temperature_c: Some(40),
            temperature_warning_c: Some(-32768),
            temperature_critical_c: Some(-32768),
        });
        assert_eq!(result.rating, HealthRating::Good);
    }

    #[test]
    fn suggests_next_step_for_missing_health_data() {
        assert!(health_data_hint(false, true, false).contains("administrator"));
        assert!(health_data_hint(false, true, true).contains("USB drive"));
        assert!(health_data_hint(true, false, false).contains("NVMe health log"));
        assert!(health_data_hint(false, false, true).contains("RAID"));
    }

    #[test]
    fn records_history_points_and_caps_them() {
        let mut disk = sample_disk();
        let mut history = Vec::new();
        for step in 1..=250u64 {
            disk.temperature_c = Some(30 + (step % 5) as i32);
            record_disk_snapshot(&mut history, &[disk.clone()], step);
        }
        let entry = history_for_disk(&history, disk.number).expect("history");
        assert_eq!(entry.points.len(), MAX_DISK_HISTORY_POINTS);
        assert_eq!(entry.points.first().map(|point| point.timestamp), Some(51));
        assert_eq!(entry.points.last().map(|point| point.timestamp), Some(250));
        let point = &entry.points[0];
        assert_eq!(point.reallocated_sectors, Some(2));
        assert_eq!(point.crc_errors, Some(7));
        assert_eq!(point.health, HealthRating::Caution);
        assert_eq!(point.temperature_c, Some(31));
    }

    #[test]
    fn history_metrics_and_stats_are_honest_about_missing_data() {
        let disk = sample_disk();
        let point = history_point(1_797_780_645, &disk);
        let points = vec![point.clone()];
        let stats = metric_stats(&points, DiskHistoryMetric::Temperature);
        assert_eq!(stats.count, 1);
        assert_eq!(stats.latest, Some(35.0));
        assert_eq!(stats.min, Some(35.0));
        assert_eq!(stats.max, Some(35.0));
        assert_eq!(stats.average, Some(35.0));
        assert_eq!(DiskHistoryMetric::Temperature.format_value(35.0), "35 °C");
        assert_eq!(DiskHistoryMetric::Health.format_value(2.0), "Good");
        assert_eq!(DiskHistoryMetric::Health.format_value(1.0), "Caution");
        assert_eq!(DiskHistoryMetric::LifeRemaining.format_value(98.0), "98%");
        assert_eq!(DiskHistoryMetric::PowerOnHours.format_value(1234.0), "1234 h");
        assert!(DiskHistoryMetric::Temperature.has_data(&points));
        assert!(!DiskHistoryMetric::NvmeMediaErrors.has_data(&points));
        let empty = metric_stats(&points, DiskHistoryMetric::NvmeMediaErrors);
        assert_eq!(empty, DiskHistoryStats::default());
    }

    #[test]
    fn disk_history_json_round_trips_and_rejects_garbage() {
        let disk = sample_disk();
        let mut history = Vec::new();
        record_disk_snapshot(&mut history, &[disk], 1_000);
        let parsed = parse_disk_history(&encode_disk_history(&history)).expect("history");
        assert_eq!(parsed, history);
        assert_eq!(parse_disk_history("not json"), None);
        assert_eq!(parse_disk_history("{}"), None);
        assert_eq!(parse_disk_history(r#"{"drives":[]}"#), Some(Vec::new()));
        let bad_values = r#"{"drives":[{"disk_number":0,"model":"X","points":[
            {"timestamp":10,"health":"good","temperature_c":999,"nvme_percentage_used":300},
            {"timestamp":10,"health":"caution","temperature_c":40},
            {"timestamp":0,"health":"good"}
        ]}]}"#;
        let parsed = parse_disk_history(bad_values).expect("history");
        assert_eq!(parsed[0].points.len(), 1);
        assert_eq!(parsed[0].points[0].health, HealthRating::Caution);
        assert_eq!(parsed[0].points[0].temperature_c, Some(40));
        assert_eq!(parsed[0].points[0].nvme_percentage_used, None);
    }

    #[test]
    fn disk_history_load_missing_is_empty_and_save_round_trips() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "ferrite-disk-history-test-{}-{stamp}",
            std::process::id()
        ));
        let path = dir.join("Ferrite").join("disk-history.json");
        assert_eq!(load_disk_history(&path), Ok(Vec::new()));
        let mut history = Vec::new();
        record_disk_snapshot(&mut history, &[sample_disk()], 42);
        assert_eq!(save_disk_history(&path, &history), Ok(()));
        assert_eq!(load_disk_history(&path), Ok(history));
        std::fs::write(&path, "not json").expect("write corrupt history");
        assert!(load_disk_history(&path).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn builds_copyable_disk_report() {
        let disk = sample_disk();
        let text = disk_report_text(&disk);
        assert!(text.contains("Disk 1: Demo SSD 500GB"));
        assert!(text.contains("Health: Caution"));
        assert!(text.contains("Interface: SATA"));
        assert!(text.contains("Drive letters: E:"));
        assert!(text.contains("Power-on hours: 12,345"));
        assert!(text.contains("S.M.A.R.T. attributes:"));
        assert!(text.contains("Power-on hours"));
        assert!(text.contains("30 °C (min 20, max 60)"));

        let mut unknown = disk.clone();
        unknown.health = HealthRating::Unknown;
        unknown.health_hint = Some("Run Ferrite as administrator to retry.".to_string());
        unknown.smart_attributes.clear();
        let text = disk_report_text(&unknown);
        assert!(text.contains("Health: Unknown"));
        assert!(text.contains("Run Ferrite as administrator"));

        let all = all_disks_report_text(&[disk]);
        assert!(all.contains("Demo SSD 500GB"));
        assert_eq!(all_disks_report_text(&[]), "No drives were found.");
    }

    #[test]
    fn normalizes_drive_letters() {
        assert_eq!(normalize_drive_letter("c:"), Some("C:".to_string()));
        assert_eq!(normalize_drive_letter(" D: "), Some("D:".to_string()));
        assert_eq!(normalize_drive_letter("C"), None);
        assert_eq!(normalize_drive_letter("C:\\"), None);
        assert_eq!(normalize_drive_letter("CD:"), None);
        assert_eq!(normalize_drive_letter("1:"), None);
        assert_eq!(normalize_drive_letter(""), None);
        assert_eq!(normalize_drive_letter("C: /C"), None);
    }

    #[test]
    fn builds_fixed_defrag_arguments_per_action() {
        assert_eq!(
            defrag_args("c:", VolumeAction::Defragment),
            Some(vec![
                "C:".to_string(),
                "/D".to_string(),
                "/U".to_string(),
                "/V".to_string()
            ])
        );
        assert_eq!(
            defrag_args("D:", VolumeAction::Trim),
            Some(vec![
                "D:".to_string(),
                "/L".to_string(),
                "/U".to_string(),
                "/V".to_string()
            ])
        );
        assert!(defrag_args("all", VolumeAction::Defragment).is_none());
        assert!(defrag_args("/C", VolumeAction::Trim).is_none());
        assert_eq!(
            defrag_command_preview("c:", VolumeAction::Trim).as_deref(),
            Some("defrag.exe C: /L /U /V")
        );
        assert_eq!(defrag_command_preview("bad", VolumeAction::Defragment), None);
    }

    #[test]
    fn picks_maintenance_action_by_media_and_bus() {
        let mut disk = sample_disk();
        assert_eq!(volume_action(&disk), Some(VolumeAction::Trim));
        disk.media = MediaKind::Hdd;
        assert_eq!(volume_action(&disk), Some(VolumeAction::Defragment));
        disk.media = MediaKind::Unknown;
        assert_eq!(volume_action(&disk), None);
        assert!(volume_action_hint(&disk).contains("SSD or an HDD"));
        disk.media = MediaKind::Ssd;
        disk.bus = "USB";
        assert_eq!(volume_action(&disk), None);
        assert!(volume_action_hint(&disk).contains("USB and SD"));
        disk.bus = "SD";
        assert_eq!(volume_action(&disk), None);
    }

    #[test]
    fn summarizes_maintenance_outcomes() {
        let ok = maintenance_outcome("c:", VolumeAction::Defragment, false, Some(0));
        assert!(ok.success);
        assert!(!ok.cancelled);
        assert_eq!(ok.letter, "C:");
        assert_eq!(ok.summary, "Defragmentation finished on C:.");

        let trimmed = maintenance_outcome("C:", VolumeAction::Trim, false, Some(0));
        assert!(trimmed.success);
        assert_eq!(trimmed.summary, "TRIM finished on C:.");

        let stopped = maintenance_outcome("C:", VolumeAction::Trim, true, None);
        assert!(!stopped.success);
        assert!(stopped.cancelled);
        assert_eq!(stopped.summary, "TRIM of C: was stopped.");

        let failed = maintenance_outcome("C:", VolumeAction::Defragment, false, Some(7));
        assert!(!failed.success);
        assert!(failed.summary.contains("code 7"));

        let no_code = maintenance_outcome("C:", VolumeAction::Defragment, false, None);
        assert!(!no_code.success);
        assert!(no_code.summary.contains("without an exit code"));
    }

    #[test]
    fn maps_media_kind_from_bus_and_seek_penalty() {
        assert_eq!(media_kind(BUS_NVME, Some(true)), MediaKind::Ssd);
        assert_eq!(media_kind(11, Some(true)), MediaKind::Hdd);
        assert_eq!(media_kind(11, Some(false)), MediaKind::Ssd);
        assert_eq!(media_kind(11, None), MediaKind::Unknown);
    }

    #[test]
    fn allows_actions_only_for_matching_media_and_internal_buses() {
        assert!(action_allowed("SATA", MediaKind::Hdd, VolumeAction::Defragment));
        assert!(action_allowed("NVMe", MediaKind::Ssd, VolumeAction::Trim));
        assert!(!action_allowed("SATA", MediaKind::Hdd, VolumeAction::Trim));
        assert!(!action_allowed("SATA", MediaKind::Ssd, VolumeAction::Defragment));
        assert!(!action_allowed("SATA", MediaKind::Unknown, VolumeAction::Defragment));
        assert!(!action_allowed("USB", MediaKind::Hdd, VolumeAction::Defragment));
        assert!(!action_allowed("SD", MediaKind::Ssd, VolumeAction::Trim));
    }

    #[test]
    fn trim_setting_defaults_to_allowed_and_requires_zero() {
        assert!(trim_allowed(None));
        assert!(trim_allowed(Some(0)));
        assert!(!trim_allowed(Some(1)));
        assert!(!trim_allowed(Some(2)));
    }
}
