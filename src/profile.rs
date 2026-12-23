//! Saved user preferences in `%LOCALAPPDATA%\Ferrite\profile.json`.
//!
//! The profile keeps only choices the user made: theme and accent color,
//! startup page and sidebar preferences, Cleaner checkboxes, RAM booster
//! settings, and favorite Speedtest servers. It never stores consent, scan
//! results, API keys, or anything from the network. Missing or malformed files
//! fall back to defaults so a bad file cannot block the app.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::cleaner::CleanCategory;
use crate::speedtest::{self, SpeedLocation};

pub const DEFAULT_BOOSTER_THRESHOLD_PERCENT: u32 = 15;
pub const DEFAULT_BOOSTER_INTERVAL_SECS: u64 = 60;
pub const MIN_BOOSTER_THRESHOLD_PERCENT: u32 = 5;
pub const MAX_BOOSTER_THRESHOLD_PERCENT: u32 = 50;
pub const MIN_BOOSTER_INTERVAL_SECS: u64 = 15;
pub const MAX_BOOSTER_INTERVAL_SECS: u64 = 600;

/// Page ids that can be saved as the last open page.
pub const PAGE_IDS: [&str; 17] = [
    "overview",
    "diagnostics",
    "bsod",
    "restore",
    "eventlog",
    "hardware-checks",
    "cleaner",
    "disks",
    "files",
    "uninstaller",
    "security",
    "processes",
    "startup",
    "ram",
    "network",
    "tweaks",
    "updates",
];

/// Theme choice saved in the profile.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ThemeSetting {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemeSetting {
    pub const ALL: [ThemeSetting; 3] = [Self::System, Self::Light, Self::Dark];

    pub fn id(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    pub fn from_id(value: &str) -> Option<Self> {
        match value {
            "system" => Some(Self::System),
            "light" => Some(Self::Light),
            "dark" => Some(Self::Dark),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }
}

/// Accent color preset saved in the profile.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AccentSetting {
    #[default]
    Copper,
    Teal,
    Blue,
    Violet,
    Slate,
}

impl AccentSetting {
    pub const ALL: [AccentSetting; 5] = [
        Self::Copper,
        Self::Teal,
        Self::Blue,
        Self::Violet,
        Self::Slate,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Copper => "copper",
            Self::Teal => "teal",
            Self::Blue => "blue",
            Self::Violet => "violet",
            Self::Slate => "slate",
        }
    }

    pub fn from_id(value: &str) -> Option<Self> {
        match value {
            "copper" => Some(Self::Copper),
            "teal" => Some(Self::Teal),
            "blue" => Some(Self::Blue),
            "violet" => Some(Self::Violet),
            "slate" => Some(Self::Slate),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Copper => "Copper",
            Self::Teal => "Teal",
            Self::Blue => "Blue",
            Self::Violet => "Violet",
            Self::Slate => "Slate",
        }
    }
}

/// Saved preferences. `cleaner_categories` is `None` when the user has never
/// saved Cleaner picks, so the UI can apply its own defaults.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    pub theme: ThemeSetting,
    pub accent: AccentSetting,
    pub remember_last_page: bool,
    pub last_page: String,
    pub start_sidebar_collapsed: bool,
    pub cleaner_categories: Option<Vec<String>>,
    pub booster_enabled: bool,
    pub booster_threshold_percent: u32,
    pub booster_interval_secs: u64,
    pub speedtest_favorites: Vec<SpeedLocation>,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            theme: ThemeSetting::System,
            accent: AccentSetting::Copper,
            remember_last_page: false,
            last_page: String::new(),
            start_sidebar_collapsed: false,
            cleaner_categories: None,
            booster_enabled: false,
            booster_threshold_percent: DEFAULT_BOOSTER_THRESHOLD_PERCENT,
            booster_interval_secs: DEFAULT_BOOSTER_INTERVAL_SECS,
            speedtest_favorites: Vec::new(),
        }
    }
}

impl Profile {
    /// Keep Cleaner ids that map to a built-in category, in the built-in order.
    pub fn sanitize_cleaner_ids(ids: &[String]) -> Vec<String> {
        CleanCategory::ALL
            .iter()
            .filter(|category| ids.iter().any(|id| id == category.id()))
            .map(|category| category.id().to_string())
            .collect()
    }

    /// Keep only a known page id so a bad profile cannot point at a missing page.
    pub fn sanitize_page_id(id: &str) -> String {
        let trimmed = id.trim();
        if PAGE_IDS.contains(&trimmed) {
            trimmed.to_string()
        } else {
            String::new()
        }
    }

    /// Store a Cleaner pick list using the built-in order.
    pub fn set_cleaner_picks(&mut self, picks: &[CleanCategory]) {
        self.cleaner_categories = Some(
            CleanCategory::ALL
                .iter()
                .filter(|category| picks.contains(category))
                .map(|category| category.id().to_string())
                .collect(),
        );
    }

    /// Apply clamping and favorite sanitizing to values loaded from disk or UI.
    pub fn sanitize(&mut self) {
        self.booster_threshold_percent = self
            .booster_threshold_percent
            .clamp(MIN_BOOSTER_THRESHOLD_PERCENT, MAX_BOOSTER_THRESHOLD_PERCENT);
        self.booster_interval_secs = self
            .booster_interval_secs
            .clamp(MIN_BOOSTER_INTERVAL_SECS, MAX_BOOSTER_INTERVAL_SECS);
        self.speedtest_favorites = speedtest::sanitize_favorite_servers(
            std::mem::take(&mut self.speedtest_favorites),
        );
        if let Some(ids) = &self.cleaner_categories {
            self.cleaner_categories = Some(Self::sanitize_cleaner_ids(ids));
        }
        self.last_page = Self::sanitize_page_id(&self.last_page);
    }
}

fn location_json(location: &SpeedLocation) -> Value {
    json!({
        "id": location.id,
        "name": location.name,
        "country": location.country,
        "sponsor": location.sponsor,
        "host": location.host,
    })
}

fn parse_location(value: &Value) -> Option<SpeedLocation> {
    let object = value.as_object()?;
    let field = |name: &str| object.get(name).and_then(Value::as_str).unwrap_or("");
    let location = SpeedLocation {
        id: field("id").to_string(),
        name: field("name").to_string(),
        country: field("country").to_string(),
        sponsor: field("sponsor").to_string(),
        host: field("host").to_string(),
    };
    speedtest::sanitize_location(&location)
}

/// Serialize the profile as readable JSON.
pub fn encode(profile: &Profile) -> String {
    let value = json!({
        "version": 1,
        "appearance": {
            "theme": profile.theme.id(),
            "accent": profile.accent.id(),
        },
        "behavior": {
            "remember_last_page": profile.remember_last_page,
            "start_sidebar_collapsed": profile.start_sidebar_collapsed,
            "last_page": profile.last_page,
        },
        "cleaner_categories": profile.cleaner_categories,
        "booster": {
            "enabled": profile.booster_enabled,
            "threshold_percent": profile.booster_threshold_percent,
            "interval_secs": profile.booster_interval_secs,
        },
        "speedtest_favorites": profile
            .speedtest_favorites
            .iter()
            .map(location_json)
            .collect::<Vec<_>>(),
    });
    let mut text = serde_json::to_string_pretty(&value).unwrap_or_else(|_| "{}".to_string());
    text.push('\n');
    text
}

/// Parse saved profile JSON. Returns `None` for malformed or non-object data.
pub fn parse(text: &str) -> Option<Profile> {
    let value: Value = serde_json::from_str(text.trim().trim_start_matches('\u{feff}')).ok()?;
    let object = value.as_object()?;
    let mut profile = Profile::default();
    if let Some(appearance) = object.get("appearance").and_then(Value::as_object) {
        if let Some(theme) = appearance
            .get("theme")
            .and_then(Value::as_str)
            .and_then(ThemeSetting::from_id)
        {
            profile.theme = theme;
        }
        if let Some(accent) = appearance
            .get("accent")
            .and_then(Value::as_str)
            .and_then(AccentSetting::from_id)
        {
            profile.accent = accent;
        }
    }
    if let Some(behavior) = object.get("behavior").and_then(Value::as_object) {
        if let Some(remember) = behavior.get("remember_last_page").and_then(Value::as_bool) {
            profile.remember_last_page = remember;
        }
        if let Some(collapsed) = behavior
            .get("start_sidebar_collapsed")
            .and_then(Value::as_bool)
        {
            profile.start_sidebar_collapsed = collapsed;
        }
        if let Some(page) = behavior.get("last_page").and_then(Value::as_str) {
            profile.last_page = page.to_string();
        }
    }
    if let Some(categories) = object.get("cleaner_categories") {
        if let Some(items) = categories.as_array() {
            let ids: Vec<String> = items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect();
            profile.cleaner_categories = Some(Profile::sanitize_cleaner_ids(&ids));
        }
    }
    if let Some(booster) = object.get("booster").and_then(Value::as_object) {
        if let Some(enabled) = booster.get("enabled").and_then(Value::as_bool) {
            profile.booster_enabled = enabled;
        }
        if let Some(threshold) = booster
            .get("threshold_percent")
            .and_then(Value::as_u64)
            .map(|value| value.min(u32::MAX as u64) as u32)
        {
            profile.booster_threshold_percent = threshold;
        }
        if let Some(interval) = booster.get("interval_secs").and_then(Value::as_u64) {
            profile.booster_interval_secs = interval;
        }
    }
    if let Some(items) = object.get("speedtest_favorites").and_then(Value::as_array) {
        profile.speedtest_favorites = items.iter().filter_map(parse_location).collect();
    }
    profile.sanitize();
    Some(profile)
}

/// Local profile path in `%LOCALAPPDATA%\Ferrite\profile.json`.
#[cfg(windows)]
pub fn default_path() -> Result<PathBuf, String> {
    crate::winutil::local_app_data_dir()
        .map(|base| base.join("Ferrite").join("profile.json"))
        .ok_or_else(|| "Could not find the local app data folder for saved settings.".to_string())
}

/// Load the profile. A missing file returns defaults.
pub fn load(path: &Path) -> Result<Profile, String> {
    match fs::read_to_string(path) {
        Ok(text) => parse(&text).ok_or_else(|| {
            format!(
                "The saved settings in {} could not be read. Defaults are in use until the next save.",
                path.display()
            )
        }),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Profile::default()),
        Err(error) => Err(format!(
            "Could not read the saved settings in {}: {error}",
            path.display()
        )),
    }
}

/// Save the profile, replacing the previous file.
pub fn save(path: &Path, profile: &Profile) -> Result<(), String> {
    let mut clean = profile.clone();
    clean.sanitize();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| {
            format!(
                "Could not create the folder for saved settings ({}): {error}",
                parent.display()
            )
        })?;
    }
    let temp = path.with_extension(format!("json.{}.tmp", std::process::id()));
    if let Err(error) = fs::write(&temp, encode(&clean)) {
        let _ = fs::remove_file(&temp);
        return Err(format!(
            "Could not write saved settings to {}: {error}",
            temp.display()
        ));
    }
    fs::rename(&temp, path).map_err(|error| {
        let _ = fs::remove_file(&temp);
        format!(
            "Could not update saved settings in {}: {error}",
            path.display()
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(name: &str) -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "ferrite-profile-test-{}-{stamp}-{name}",
            std::process::id()
        ))
    }

    fn sample_location(id: &str, host: &str) -> SpeedLocation {
        SpeedLocation {
            id: id.to_string(),
            name: "Alpha City".to_string(),
            country: "AA".to_string(),
            sponsor: "Sponsor".to_string(),
            host: host.to_string(),
        }
    }

    #[test]
    fn round_trips_profile_values() {
        let mut profile = Profile::default();
        profile.set_cleaner_picks(&[CleanCategory::UserTemp, CleanCategory::ShaderCache]);
        profile.booster_enabled = true;
        profile.booster_threshold_percent = 25;
        profile.booster_interval_secs = 120;
        profile.speedtest_favorites = vec![sample_location("1", "speed.example.test:8080")];
        profile.theme = ThemeSetting::Dark;
        profile.accent = AccentSetting::Violet;
        profile.remember_last_page = true;
        profile.last_page = "files".to_string();
        profile.start_sidebar_collapsed = true;
        let parsed = parse(&encode(&profile)).expect("profile");
        assert_eq!(parsed, profile);
        assert_eq!(parsed.cleaner_categories.as_deref(), Some(&["user-temp".to_string(), "shader-cache".to_string()][..]));
    }

    #[test]
    fn defaults_and_clamps_bad_values() {
        assert_eq!(parse("{}"), Some(Profile::default()));
        assert_eq!(parse("not json"), None);
        assert_eq!(parse("[]"), None);
        let parsed = parse(
            r#"{
                "cleaner_categories": ["windows-temp", "bogus", "user-temp"],
                "booster": {"enabled": true, "threshold_percent": 500, "interval_secs": 1},
                "speedtest_favorites": [
                    {"id": "1", "name": "Good", "host": "speed.example.test:8080"},
                    {"id": "2", "name": "Bad", "host": "http://evil.test"},
                    {"id": "1", "name": "Dupe", "host": "other.example.test:8080"}
                ]
            }"#,
        )
        .expect("profile");
        assert_eq!(
            parsed.cleaner_categories,
            Some(vec!["user-temp".to_string(), "windows-temp".to_string()])
        );
        assert!(parsed.booster_enabled);
        assert_eq!(parsed.booster_threshold_percent, 50);
        assert_eq!(parsed.booster_interval_secs, 15);
        assert_eq!(parsed.speedtest_favorites.len(), 1);
        assert_eq!(parsed.speedtest_favorites[0].name, "Good");
    }

    #[test]
    fn bad_appearance_and_page_values_fall_back_to_defaults() {
        let parsed = parse(
            r#"{
                "appearance": {"theme": "neon", "accent": "magenta"},
                "behavior": {"remember_last_page": true, "start_sidebar_collapsed": true, "last_page": "missing-page"},
                "cleaner_categories": ["user-temp"]
            }"#,
        )
        .expect("profile");
        assert_eq!(parsed.theme, ThemeSetting::System);
        assert_eq!(parsed.accent, AccentSetting::Copper);
        assert!(parsed.remember_last_page);
        assert!(parsed.start_sidebar_collapsed);
        assert_eq!(parsed.last_page, "");
        assert_eq!(parsed.cleaner_categories, Some(vec!["user-temp".to_string()]));
        assert_eq!(Profile::sanitize_page_id(" files "), "files");
        assert_eq!(Profile::sanitize_page_id("nope"), "");
    }

    #[test]
    fn older_profiles_without_new_settings_still_load() {
        let parsed = parse(
            r#"{
                "version": 1,
                "cleaner_categories": ["windows-temp"],
                "booster": {"enabled": true, "threshold_percent": 20, "interval_secs": 90},
                "speedtest_favorites": []
            }"#,
        )
        .expect("profile");
        assert_eq!(parsed.theme, ThemeSetting::System);
        assert_eq!(parsed.accent, AccentSetting::Copper);
        assert!(!parsed.remember_last_page);
        assert!(!parsed.start_sidebar_collapsed);
        assert_eq!(parsed.last_page, "");
        assert!(parsed.booster_enabled);
    }

    #[test]
    fn empty_cleaner_picks_are_preserved_as_some_empty() {
        let parsed = parse(r#"{"cleaner_categories":[]}"#).expect("profile");
        assert_eq!(parsed.cleaner_categories, Some(Vec::new()));
    }

    #[test]
    fn load_missing_is_default_and_save_round_trips() {
        let dir = temp_dir("roundtrip");
        let path = dir.join("Ferrite").join("profile.json");
        assert_eq!(load(&path), Ok(Profile::default()));
        let mut profile = Profile::default();
        profile.booster_enabled = true;
        profile.speedtest_favorites = vec![sample_location("9", "speed.example.test:8080")];
        assert_eq!(save(&path, &profile), Ok(()));
        assert_eq!(load(&path), Ok(profile.clone()));
        fs::write(&path, "not json").expect("write corrupt profile");
        assert!(load(&path).is_err());
        let _ = fs::remove_dir_all(&dir);
    }
}
