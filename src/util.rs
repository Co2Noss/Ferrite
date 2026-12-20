//! Small, platform-independent helpers used across the application.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Format a byte count with binary units (1 KB = 1024 bytes).
pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    let mut unit = 0usize;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if value >= 100.0 {
        format!("{value:.0} {}", UNITS[unit])
    } else if value >= 10.0 {
        format!("{value:.1} {}", UNITS[unit])
    } else {
        format!("{value:.2} {}", UNITS[unit])
    }
}

/// Format a whole number of seconds as a compact human-readable duration.
pub fn format_duration_short(total_secs: u64) -> String {
    let days = total_secs / 86_400;
    let hours = (total_secs % 86_400) / 3_600;
    let minutes = (total_secs % 3_600) / 60;
    let seconds = total_secs % 60;
    if days > 0 {
        format!("{days}d {hours}h")
    } else if hours > 0 {
        format!("{hours}h {minutes}m")
    } else if minutes > 0 {
        format!("{minutes}m {seconds}s")
    } else {
        format!("{seconds}s")
    }
}

/// Format elapsed time as a stopwatch value (`mm:ss` or `h:mm:ss`).
pub fn format_elapsed(elapsed: Duration) -> String {
    let total = elapsed.as_secs();
    let hours = total / 3_600;
    let minutes = (total % 3_600) / 60;
    let seconds = total % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}

fn unix_seconds_to_utc(secs: u64) -> (i64, u32, u32, u32, u32, u32) {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;

    // Howard Hinnant's civil-from-days algorithm (proleptic Gregorian calendar).
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    if month <= 2 {
        year += 1;
    }

    let hour = (rem / 3_600) as u32;
    let minute = ((rem % 3_600) / 60) as u32;
    let second = (rem % 60) as u32;
    (year, month, day, hour, minute, second)
}

/// UTC timestamp for safe use in filenames, e.g. `20261220-153045`.
pub fn file_timestamp_for_secs(secs: u64) -> String {
    let (year, month, day, hour, minute, second) = unix_seconds_to_utc(secs);
    format!("{year:04}{month:02}{day:02}-{hour:02}{minute:02}{second:02}")
}

/// UTC timestamp for display, e.g. `2026-12-20 15:30:45 UTC`.
pub fn display_timestamp_for_secs(secs: u64) -> String {
    let (year, month, day, hour, minute, second) = unix_seconds_to_utc(secs);
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02} UTC")
}

/// Current UTC timestamp for safe use in filenames.
pub fn file_timestamp_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    file_timestamp_for_secs(secs)
}

/// Shorten text to at most `max_chars` characters, adding an ellipsis if cut.
pub fn truncate_chars(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_string();
    }
    let keep = max_chars.saturating_sub(1);
    let mut out: String = text.chars().take(keep).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_bytes_with_binary_units() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(1023), "1023 B");
        assert_eq!(format_bytes(1024), "1.00 KB");
        assert_eq!(format_bytes(12 * 1024), "12.0 KB");
        assert_eq!(format_bytes(512 * 1024 * 1024), "512 MB");
        assert_eq!(format_bytes(2 * 1024 * 1024 * 1024), "2.00 GB");
    }

    #[test]
    fn formats_durations() {
        assert_eq!(format_duration_short(45), "45s");
        assert_eq!(format_duration_short(185), "3m 5s");
        assert_eq!(format_duration_short(3 * 3600 + 12 * 60), "3h 12m");
        assert_eq!(format_duration_short(2 * 86_400 + 4 * 3600), "2d 4h");
        assert_eq!(format_elapsed(Duration::from_secs(5)), "00:05");
        assert_eq!(format_elapsed(Duration::from_secs(3_661)), "1:01:01");
    }

    #[test]
    fn converts_unix_time_to_utc() {
        assert_eq!(file_timestamp_for_secs(0), "19700101-000000");
        // 2026-12-20 15:30:45 UTC
        assert_eq!(file_timestamp_for_secs(1_797_780_645), "20261220-153045");
        assert_eq!(
            display_timestamp_for_secs(1_797_780_645),
            "2026-12-20 15:30:45 UTC"
        );
        // Leap day.
        assert_eq!(file_timestamp_for_secs(1_709_164_800), "20240229-000000");
    }

    #[test]
    fn truncates_on_character_boundaries() {
        assert_eq!(truncate_chars("Ferrite", 7), "Ferrite");
        assert_eq!(truncate_chars("Ferrite toolkit", 8), "Ferrite…");
        assert_eq!(truncate_chars("héllo wörld", 6), "héllo…");
    }
}
