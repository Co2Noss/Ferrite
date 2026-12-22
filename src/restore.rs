//! System Restore: list restore points, create one on request, and start a
//! restore only after the user confirms it.
//!
//! Reading restore points goes through the `SystemRestore` WMI class in
//! `ROOT\DEFAULT`. Creating a point uses the documented `SRSetRestorePointW`
//! begin/end pair. Restoring and turning on System Protection call
//! `SystemRestore.Restore` and `SystemRestore.Enable`. All Windows calls sit
//! behind `#[cfg(windows)]`; labels, description handling, sorting, and status
//! hints are pure and tested on any host.

/// Most restore points shown on the page, newest first.
pub const MAX_RESTORE_POINTS: usize = 50;

/// Longest description Ferrite sends when it creates a restore point.
const MAX_DESCRIPTION_CHARS: usize = 200;
/// Fallback description when the user leaves the field empty.
const DEFAULT_DESCRIPTION: &str = "Ferrite restore point";

/// One restore point reported by Windows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestorePoint {
    pub sequence: u32,
    pub description: String,
    /// Creation time in Unix seconds (UTC) when Windows reported a valid date.
    pub time_secs: Option<u64>,
    pub restore_type: u32,
}

impl RestorePoint {
    /// Short timestamp for the list, e.g. `2026-12-20 15:30 UTC`.
    pub fn date_text(&self) -> String {
        match self.time_secs {
            Some(secs) => crate::util::short_timestamp(secs),
            None => "Unknown date".to_string(),
        }
    }

    /// Plain label for the restore point type.
    pub fn type_label(&self) -> &'static str {
        describe_restore_type(self.restore_type)
    }
}

/// Plain label for `RESTOREPOINTINFO_TYPE` values.
pub fn describe_restore_type(value: u32) -> &'static str {
    match value {
        0 => "App install",
        10 => "Driver install",
        12 => "System settings change",
        13 => "Cancelled operation",
        16 => "Manual checkpoint",
        17 => "Windows Update",
        _ => "Other",
    }
}

/// Trim and collapse whitespace in a restore point description, replace an
/// empty one with a clear default, and cap it at [`MAX_DESCRIPTION_CHARS`].
pub fn normalize_description(input: &str) -> String {
    let cleaned = crate::util::clean_inline(input);
    if cleaned.is_empty() {
        return DEFAULT_DESCRIPTION.to_string();
    }
    crate::util::truncate_chars(&cleaned, MAX_DESCRIPTION_CHARS)
}

/// Sort restore points newest first. Points without a known time sort after
/// dated ones, then by sequence number.
pub fn sort_restore_points(points: &mut [RestorePoint]) {
    points.sort_by(|left, right| {
        let left_key = (left.time_secs.is_some(), left.time_secs.unwrap_or(0), left.sequence);
        let right_key = (
            right.time_secs.is_some(),
            right.time_secs.unwrap_or(0),
            right.sequence,
        );
        right_key.cmp(&left_key)
    });
}

/// Turn a System Restore status code or Win32 error into a short sentence with
/// a next step.
pub fn describe_status(code: u32) -> String {
    match code {
        0 => "Windows completed the request.".to_string(),
        5 | 0x8007_0005 => {
            "Access denied. Run Ferrite as Administrator, and make sure System Protection is turned on for the system drive."
                .to_string()
        }
        112 | 0x8007_0070 => {
            "There is not enough free disk space to create a restore point. Free some space and try again."
                .to_string()
        }
        1058 | 0x8007_0422 => {
            "System Protection or the System Restore service is turned off. Turn on System Protection in Windows, then try again."
                .to_string()
        }
        1060 | 0x8007_0424 => {
            "The System Restore service is not installed on this PC.".to_string()
        }
        other => format!(
            "Windows refused the System Restore request (code 0x{other:08X}). Make sure System Protection is turned on for the system drive, then try again."
        ),
    }
}

#[cfg(windows)]
fn system_drive_root() -> String {
    use windows::Win32::UI::Shell::FOLDERID_Windows;

    let letter = crate::winutil::known_folder(&FOLDERID_Windows)
        .and_then(|path| path.to_string_lossy().chars().next())
        .filter(|letter| letter.is_ascii_alphabetic())
        .map(|letter| letter.to_ascii_uppercase());
    match letter {
        Some(letter) => format!("{letter}:\\"),
        None => "C:\\".to_string(),
    }
}

/// Read restore points from Windows. Requires Administrator rights and System
/// Protection; Windows returns an access-denied message otherwise.
#[cfg(windows)]
pub fn list_restore_points() -> Result<Vec<RestorePoint>, String> {
    let _com = crate::wmiutil::init_com()
        .ok_or_else(|| "Could not start Windows Management Instrumentation.".to_string())?;
    let services = crate::wmiutil::connect_wmi(r"ROOT\DEFAULT")
        .ok_or_else(|| "Could not connect to Windows Management Instrumentation.".to_string())?;
    let objects = crate::wmiutil::query_objects(
        &services,
        "SELECT SequenceNumber, Description, CreationTime, RestorePointType FROM SystemRestore",
        usize::MAX,
        crate::wmiutil::QUERY_TIMEOUT,
    )?;

    let mut points: Vec<RestorePoint> = objects
        .iter()
        .filter_map(|object| {
            let sequence = crate::wmiutil::u32_value(object, "SequenceNumber")?;
            let description = crate::wmiutil::text(object, "Description")
                .map(|text| crate::util::clean_inline(&text))
                .filter(|text| !text.is_empty())
                .unwrap_or_else(|| "Restore point".to_string());
            Some(RestorePoint {
                sequence,
                description,
                time_secs: crate::wmiutil::timestamp_secs(object, "CreationTime"),
                restore_type: crate::wmiutil::u32_value(object, "RestorePointType").unwrap_or(0),
            })
        })
        .collect();
    sort_restore_points(&mut points);
    points.truncate(MAX_RESTORE_POINTS);
    Ok(points)
}

/// Create a manual restore point with `SRSetRestorePointW`. The begin call
/// creates the point and the end call closes the change so Windows keeps it.
/// Returns the new sequence number.
#[cfg(windows)]
pub fn create_restore_point(description: &str) -> Result<u32, String> {
    use windows::Win32::Foundation::GetLastError;
    use windows::Win32::System::Restore::{
        RESTOREPOINTINFOW, SRSetRestorePointW, STATEMGRSTATUS, BEGIN_SYSTEM_CHANGE,
        END_SYSTEM_CHANGE, MAX_DESC_W, MODIFY_SETTINGS,
    };

    let normalized = normalize_description(description);
    let mut description_utf16 = [0u16; MAX_DESC_W as usize];
    let mut length = 0usize;
    for unit in normalized.encode_utf16() {
        // Keep room for the terminating NUL.
        if length + 1 >= description_utf16.len() {
            break;
        }
        description_utf16[length] = unit;
        length += 1;
    }
    description_utf16[length] = 0;

    let begin_spec = RESTOREPOINTINFOW {
        dwEventType: BEGIN_SYSTEM_CHANGE,
        dwRestorePtType: MODIFY_SETTINGS,
        llSequenceNumber: 0,
        szDescription: description_utf16,
    };
    let mut begin_status = STATEMGRSTATUS::default();
    // SAFETY: `begin_spec` and `begin_status` are valid, fully initialized
    // values for the duration of the call; the API writes only into
    // `begin_status`.
    let begin_ok = unsafe { SRSetRestorePointW(&begin_spec, &mut begin_status) };
    let begin_code = begin_status.nStatus.0;
    let sequence = begin_status.llSequenceNumber;
    if !begin_ok.as_bool() || begin_code != 0 {
        let code = if !begin_ok.as_bool() && begin_code == 0 {
            // SAFETY: reading the calling thread's last error is always valid.
            unsafe { GetLastError() }.0
        } else {
            begin_code
        };
        return Err(describe_status(code));
    }
    if sequence <= 0 || sequence > i64::from(u32::MAX) {
        return Err("Windows did not return a valid restore point number.".to_string());
    }

    let end_spec = RESTOREPOINTINFOW {
        dwEventType: END_SYSTEM_CHANGE,
        dwRestorePtType: MODIFY_SETTINGS,
        llSequenceNumber: sequence,
        szDescription: description_utf16,
    };
    let mut end_status = STATEMGRSTATUS::default();
    // SAFETY: `end_spec` and `end_status` are valid, fully initialized values;
    // the call closes the change opened above and writes only into
    // `end_status`.
    let end_ok = unsafe { SRSetRestorePointW(&end_spec, &mut end_status) };
    let end_code = end_status.nStatus.0;
    if !end_ok.as_bool() || end_code != 0 {
        let code = if !end_ok.as_bool() && end_code == 0 {
            // SAFETY: reading the calling thread's last error is always valid.
            unsafe { GetLastError() }.0
        } else {
            end_code
        };
        return Err(format!(
            "The restore point started, but Windows could not finish it. {}",
            describe_status(code)
        ));
    }
    Ok(sequence as u32)
}

/// Ask Windows to restore the PC to the restore point with `sequence`.
/// Windows restarts the PC to finish; callers must confirm with the user first.
#[cfg(windows)]
pub fn restore_to_point(sequence: u32) -> Result<(), String> {
    use crate::wmiutil::MethodArg;

    if sequence == 0 {
        return Err("This restore point has no sequence number.".to_string());
    }
    let _com = crate::wmiutil::init_com()
        .ok_or_else(|| "Could not start Windows Management Instrumentation.".to_string())?;
    let services = crate::wmiutil::connect_wmi(r"ROOT\DEFAULT")
        .ok_or_else(|| "Could not connect to Windows Management Instrumentation.".to_string())?;
    let out = crate::wmiutil::exec_class_method(
        &services,
        "SystemRestore",
        "Restore",
        &[("SequenceNumber", MethodArg::UInt32(sequence))],
    )?;
    let return_value = out
        .as_ref()
        .and_then(|object| crate::wmiutil::u32_value(object, "ReturnValue"))
        .ok_or_else(|| {
            "Windows did not report whether the restore request was accepted.".to_string()
        })?;
    if return_value == 0 {
        Ok(())
    } else {
        Err(describe_status(return_value))
    }
}

/// Turn on System Protection for the system drive. Requires Administrator
/// rights; callers must confirm with the user first.
#[cfg(windows)]
pub fn enable_system_protection() -> Result<(), String> {
    use crate::wmiutil::MethodArg;

    let drive = system_drive_root();
    let _com = crate::wmiutil::init_com()
        .ok_or_else(|| "Could not start Windows Management Instrumentation.".to_string())?;
    let services = crate::wmiutil::connect_wmi(r"ROOT\DEFAULT")
        .ok_or_else(|| "Could not connect to Windows Management Instrumentation.".to_string())?;
    let out = crate::wmiutil::exec_class_method(
        &services,
        "SystemRestore",
        "Enable",
        &[
            ("Drive", MethodArg::Text(drive)),
            ("WaitTillEnabled", MethodArg::Bool(true)),
        ],
    )?;
    let return_value = out
        .as_ref()
        .and_then(|object| crate::wmiutil::u32_value(object, "ReturnValue"))
        .ok_or_else(|| {
            "Windows did not report whether System Protection was turned on.".to_string()
        })?;
    if return_value == 0 {
        Ok(())
    } else {
        Err(describe_status(return_value))
    }
}

#[cfg(not(windows))]
pub fn list_restore_points() -> Result<Vec<RestorePoint>, String> {
    Err("System Restore is only available on Windows.".to_string())
}

#[cfg(not(windows))]
pub fn create_restore_point(_description: &str) -> Result<u32, String> {
    Err("System Restore is only available on Windows.".to_string())
}

#[cfg(not(windows))]
pub fn restore_to_point(_sequence: u32) -> Result<(), String> {
    Err("System Restore is only available on Windows.".to_string())
}

#[cfg(not(windows))]
pub fn enable_system_protection() -> Result<(), String> {
    Err("System Restore is only available on Windows.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(sequence: u32, time_secs: Option<u64>, restore_type: u32) -> RestorePoint {
        RestorePoint {
            sequence,
            description: format!("Point {sequence}"),
            time_secs,
            restore_type,
        }
    }

    #[test]
    fn labels_restore_point_types() {
        assert_eq!(describe_restore_type(0), "App install");
        assert_eq!(describe_restore_type(10), "Driver install");
        assert_eq!(describe_restore_type(12), "System settings change");
        assert_eq!(describe_restore_type(13), "Cancelled operation");
        assert_eq!(describe_restore_type(16), "Manual checkpoint");
        assert_eq!(describe_restore_type(17), "Windows Update");
        assert_eq!(describe_restore_type(999), "Other");
        assert_eq!(point(1, None, 16).type_label(), "Manual checkpoint");
    }

    #[test]
    fn normalizes_descriptions_for_creation() {
        assert_eq!(normalize_description("  before   driver\n update "), "before driver update");
        assert_eq!(normalize_description("   "), "Ferrite restore point");
        let long = "é".repeat(260);
        let capped = normalize_description(&long);
        assert_eq!(capped.chars().count(), MAX_DESCRIPTION_CHARS);
        assert!(capped.ends_with('…'));
    }

    #[test]
    fn sorts_newest_first_with_undated_points_last() {
        let mut points = vec![
            point(2, Some(1_000), 16),
            point(9, None, 16),
            point(4, Some(3_000), 12),
            point(5, Some(2_000), 16),
            point(7, Some(1_000), 16),
        ];
        sort_restore_points(&mut points);
        assert_eq!(
            points.iter().map(|item| item.sequence).collect::<Vec<_>>(),
            vec![4, 5, 7, 2, 9]
        );
    }

    #[test]
    fn formats_dates_for_the_list() {
        let dated = point(1, Some(1_797_780_645), 16);
        assert_eq!(dated.date_text(), "2026-12-20 15:30 UTC");
        assert_eq!(point(1, None, 16).date_text(), "Unknown date");
    }

    #[test]
    fn describes_status_codes_with_next_steps() {
        assert!(describe_status(0).contains("completed"));
        assert!(describe_status(5).contains("Access denied"));
        assert!(describe_status(0x8007_0005).contains("Administrator"));
        assert!(describe_status(112).contains("disk space"));
        assert!(describe_status(0x8007_0070).contains("disk space"));
        assert!(describe_status(1058).contains("System Protection"));
        assert!(describe_status(1060).contains("not installed"));
        let other = describe_status(99);
        assert!(other.contains("0x00000063"));
        assert!(other.contains("System Protection"));
    }
}
