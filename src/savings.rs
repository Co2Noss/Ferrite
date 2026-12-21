//! Running total of disk space freed by Ferrite's cleanup actions.
//!
//! The total is stored locally in `%LOCALAPPDATA%\Ferrite\savings.json`.
//! State, parsing, and file helpers stay host-tested; the UI supplies the
//! file path.

use std::fs;
use std::io;
use std::path::Path;

use serde_json::Value;

/// All-time cleanup totals shown on the Overview page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Savings {
    pub bytes_freed: u64,
    pub cleanups: u64,
}

impl Savings {
    /// Add one completed cleanup. Zero-byte results are ignored so the
    /// cleanup count only includes runs that actually freed space.
    pub fn record(&mut self, freed_bytes: u64) {
        if freed_bytes == 0 {
            return;
        }
        self.bytes_freed = self.bytes_freed.saturating_add(freed_bytes);
        self.cleanups = self.cleanups.saturating_add(1);
    }
}

/// Parse the saved JSON. Returns `None` for malformed or incomplete data.
pub fn parse(text: &str) -> Option<Savings> {
    let value: Value = serde_json::from_str(text.trim().trim_start_matches('\u{feff}')).ok()?;
    let object = value.as_object()?;
    let bytes_freed = object.get("bytes_freed")?.as_u64()?;
    let cleanups = object.get("cleanups")?.as_u64()?;
    Some(Savings {
        bytes_freed,
        cleanups,
    })
}

/// Serialize the totals as a small JSON object.
pub fn encode(savings: Savings) -> String {
    format!(
        "{{\"bytes_freed\":{},\"cleanups\":{}}}\n",
        savings.bytes_freed, savings.cleanups
    )
}

/// Local path for the saved total. Windows-only, like the app's other
/// per-user data folders.
#[cfg(windows)]
pub fn default_path() -> Result<std::path::PathBuf, String> {
    crate::winutil::local_app_data_dir()
        .map(|base| base.join("Ferrite").join("savings.json"))
        .ok_or_else(|| "Could not find the local app data folder for the running total.".to_string())
}

/// Load the running total. A missing file means no cleanups yet.
pub fn load(path: &Path) -> Result<Savings, String> {
    match fs::read_to_string(path) {
        Ok(text) => parse(&text).ok_or_else(|| {
            format!(
                "The saved cleanup total in {} could not be read. New cleanups will start a new total.",
                path.display()
            )
        }),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Savings::default()),
        Err(error) => Err(format!(
            "Could not read the saved cleanup total in {}: {error}",
            path.display()
        )),
    }
}

/// Save the running total, replacing the previous file.
pub fn save(path: &Path, savings: Savings) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| {
            format!(
                "Could not create the folder for the cleanup total ({}): {error}",
                parent.display()
            )
        })?;
    }
    let temp = path.with_extension(format!("json.{}.tmp", std::process::id()));
    if let Err(error) = fs::write(&temp, encode(savings)) {
        let _ = fs::remove_file(&temp);
        return Err(format!(
            "Could not write the cleanup total to {}: {error}",
            temp.display()
        ));
    }
    fs::rename(&temp, path).map_err(|error| {
        let _ = fs::remove_file(&temp);
        format!(
            "Could not update the cleanup total in {}: {error}",
            path.display()
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "ferrite-savings-test-{}-{stamp}-{name}",
            std::process::id()
        ))
    }

    #[test]
    fn record_adds_bytes_and_counts_only_nonzero_cleanups() {
        let mut savings = Savings::default();
        savings.record(0);
        assert_eq!(savings, Savings::default());
        savings.record(1024);
        savings.record(2048);
        assert_eq!(savings.bytes_freed, 3072);
        assert_eq!(savings.cleanups, 2);
        savings.record(u64::MAX);
        assert_eq!(savings.bytes_freed, u64::MAX);
        assert_eq!(savings.cleanups, 3);
    }

    #[test]
    fn parse_and_encode_round_trip_and_reject_bad_data() {
        let savings = Savings {
            bytes_freed: 5_368_709_120,
            cleanups: 7,
        };
        assert_eq!(parse(&encode(savings)), Some(savings));
        assert_eq!(
            parse("\u{feff}{\"bytes_freed\":42,\"cleanups\":1}"),
            Some(Savings {
                bytes_freed: 42,
                cleanups: 1
            })
        );
        assert_eq!(parse("not json"), None);
        assert_eq!(parse("{}"), None);
        assert_eq!(parse("{\"bytes_freed\":42}"), None);
        assert_eq!(parse("{\"cleanups\":2}"), None);
        assert_eq!(parse("{\"bytes_freed\":-1,\"cleanups\":1}"), None);
        assert_eq!(parse("{\"bytes_freed\":\"12\",\"cleanups\":1}"), None);
    }

    #[test]
    fn load_missing_file_is_zero_and_save_round_trips() {
        let dir = temp_dir("roundtrip");
        let path = dir.join("Ferrite").join("savings.json");
        assert_eq!(load(&path), Ok(Savings::default()));
        let savings = Savings {
            bytes_freed: 12_345,
            cleanups: 3,
        };
        assert_eq!(save(&path, savings), Ok(()));
        assert_eq!(load(&path), Ok(savings));
        let updated = Savings {
            bytes_freed: 20_000,
            cleanups: 4,
        };
        assert_eq!(save(&path, updated), Ok(()));
        assert_eq!(load(&path), Ok(updated));
        fs::write(&path, "not json").expect("write corrupt total");
        assert!(load(&path).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_reports_an_error_when_the_folder_cannot_be_created() {
        let dir = temp_dir("blocked");
        fs::create_dir_all(&dir).expect("create test dir");
        let blocker = dir.join("blocker");
        fs::write(&blocker, b"file").expect("write blocker file");
        let path = blocker.join("savings.json");
        let result = save(
            &path,
            Savings {
                bytes_freed: 1,
                cleanups: 1,
            },
        );
        assert!(result.is_err());
        let _ = fs::remove_dir_all(&dir);
    }
}
