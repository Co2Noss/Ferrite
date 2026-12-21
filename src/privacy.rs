//! Privacy cleaner for popular apps.
//!
//! The app list is a fixed built-in catalog. Ferrite does not download a list
//! and does not scan the disk for programs. For each catalog app it knows the
//! documented data folders under the user's local app data and roaming app
//! data folders. Only apps whose data folders exist are shown.
//!
//! Scanning never changes files. Cleaning removes only the matched cache,
//! cookie, and history paths, never follows links, skips locked files, and
//! keeps cache folders in place.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::cleaner::{CleanResult, ScanResult};

const MAX_ERRORS: usize = 8;

/// The kinds of data the privacy cleaner can clear.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrivacyCategory {
    Cache,
    Cookies,
    History,
}

impl PrivacyCategory {
    pub const ALL: [PrivacyCategory; 3] = [
        PrivacyCategory::Cache,
        PrivacyCategory::Cookies,
        PrivacyCategory::History,
    ];

    pub fn name(self) -> &'static str {
        match self {
            PrivacyCategory::Cache => "Cache",
            PrivacyCategory::Cookies => "Cookies & sign-ins",
            PrivacyCategory::History => "Browsing history",
        }
    }

    pub fn note(self) -> &'static str {
        match self {
            PrivacyCategory::Cache => "Temporary files the app downloads again when needed.",
            PrivacyCategory::Cookies => "Saved website sessions. Clearing these signs you out of websites and apps.",
            PrivacyCategory::History => "Saved browsing history. This cannot be recovered.",
        }
    }

    /// Index into the three-item result arrays used by the UI.
    pub fn index(self) -> usize {
        match self {
            PrivacyCategory::Cache => 0,
            PrivacyCategory::Cookies => 1,
            PrivacyCategory::History => 2,
        }
    }
}

/// Built-in catalog of popular apps with well-known cache and profile folders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrivacyApp {
    Chrome,
    Edge,
    Firefox,
    Brave,
    Opera,
    Vivaldi,
    Discord,
    Slack,
    Teams,
    Spotify,
    Steam,
}

impl PrivacyApp {
    pub const ALL: [PrivacyApp; 11] = [
        PrivacyApp::Chrome,
        PrivacyApp::Edge,
        PrivacyApp::Firefox,
        PrivacyApp::Brave,
        PrivacyApp::Opera,
        PrivacyApp::Vivaldi,
        PrivacyApp::Discord,
        PrivacyApp::Slack,
        PrivacyApp::Teams,
        PrivacyApp::Spotify,
        PrivacyApp::Steam,
    ];

    pub fn id(self) -> &'static str {
        match self {
            PrivacyApp::Chrome => "chrome",
            PrivacyApp::Edge => "edge",
            PrivacyApp::Firefox => "firefox",
            PrivacyApp::Brave => "brave",
            PrivacyApp::Opera => "opera",
            PrivacyApp::Vivaldi => "vivaldi",
            PrivacyApp::Discord => "discord",
            PrivacyApp::Slack => "slack",
            PrivacyApp::Teams => "teams",
            PrivacyApp::Spotify => "spotify",
            PrivacyApp::Steam => "steam",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            PrivacyApp::Chrome => "Google Chrome",
            PrivacyApp::Edge => "Microsoft Edge",
            PrivacyApp::Firefox => "Mozilla Firefox",
            PrivacyApp::Brave => "Brave",
            PrivacyApp::Opera => "Opera",
            PrivacyApp::Vivaldi => "Vivaldi",
            PrivacyApp::Discord => "Discord",
            PrivacyApp::Slack => "Slack",
            PrivacyApp::Teams => "Microsoft Teams (classic)",
            PrivacyApp::Spotify => "Spotify",
            PrivacyApp::Steam => "Steam",
        }
    }

    pub fn note(self) -> &'static str {
        match self {
            PrivacyApp::Chrome => "All Chrome profiles. Close Chrome before clearing cookies or history.",
            PrivacyApp::Edge => "All Edge profiles. Close Edge before clearing cookies or history.",
            PrivacyApp::Firefox => "All Firefox profiles. Close Firefox before clearing cookies or history.",
            PrivacyApp::Brave => "All Brave profiles. Close Brave before clearing cookies or history.",
            PrivacyApp::Opera => "The Opera Stable profile. Close Opera before clearing cookies or history.",
            PrivacyApp::Vivaldi => "All Vivaldi profiles. Close Vivaldi before clearing cookies or history.",
            PrivacyApp::Discord => "Stable, PTB, and Canary installs. Clearing cookies signs you out.",
            PrivacyApp::Slack => "Clearing cookies signs you out of Slack.",
            PrivacyApp::Teams => "The classic desktop Teams app. Clearing cookies signs you out.",
            PrivacyApp::Spotify => "Cached audio and images in the Storage folder. Spotify downloads them again.",
            PrivacyApp::Steam => "Steam client browser cache and saved web sessions in htmlcache. Clearing it may sign you in again.",
        }
    }

    fn is_chromium_browser(self) -> bool {
        matches!(
            self,
            PrivacyApp::Chrome
                | PrivacyApp::Edge
                | PrivacyApp::Brave
                | PrivacyApp::Vivaldi
        )
    }

    fn is_electron_app(self) -> bool {
        matches!(
            self,
            PrivacyApp::Discord | PrivacyApp::Slack | PrivacyApp::Teams
        )
    }

    /// True when this app has data in the given category.
    pub fn supports(self, category: PrivacyCategory) -> bool {
        if self.is_chromium_browser()
            || matches!(
                self,
                PrivacyApp::Firefox | PrivacyApp::Opera | PrivacyApp::Vivaldi
            )
        {
            return true;
        }
        if self.is_electron_app() {
            return !matches!(category, PrivacyCategory::History);
        }
        if self == PrivacyApp::Steam {
            // htmlcache holds both the web cache and saved web sessions.
            return category == PrivacyCategory::Cookies;
        }
        matches!(category, PrivacyCategory::Cache)
    }

    /// The app's first existing data folder on this PC, for display.
    pub fn root_path(self) -> Option<PathBuf> {
        let bases = bases();
        app_roots(&bases, self).into_iter().find(|root| {
            fs::symlink_metadata(root)
                .map(|meta| meta.is_dir() && !crate::cleaner::is_link_like(&meta))
                .unwrap_or(false)
        })
    }
}

struct Bases {
    local: Option<PathBuf>,
    roaming: Option<PathBuf>,
}

#[cfg(test)]
thread_local! {
    static TEST_BASES: std::cell::RefCell<Option<Bases>> = std::cell::RefCell::new(None);
}

fn platform_bases() -> Bases {
    #[cfg(windows)]
    {
        Bases {
            local: crate::winutil::known_folder(&windows::Win32::UI::Shell::FOLDERID_LocalAppData),
            roaming: crate::winutil::known_folder(&windows::Win32::UI::Shell::FOLDERID_RoamingAppData),
        }
    }
    #[cfg(not(windows))]
    {
        Bases {
            local: std::env::var_os("LOCALAPPDATA").map(PathBuf::from),
            roaming: std::env::var_os("APPDATA").map(PathBuf::from),
        }
    }
}

fn bases() -> Bases {
    #[cfg(test)]
    if let Some(bases) = TEST_BASES.with(|slot| slot.borrow().as_ref().map(|bases| Bases {
        local: bases.local.clone(),
        roaming: bases.roaming.clone(),
    })) {
        return bases;
    }
    platform_bases()
}

fn push_opt(paths: &mut Vec<PathBuf>, path: Option<PathBuf>) {
    if let Some(path) = path {
        paths.push(path);
    }
}

/// Top-level data folders for an app (one per install channel or browser).
fn app_roots(bases: &Bases, app: PrivacyApp) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    match app {
        PrivacyApp::Chrome => push_opt(
            &mut roots,
            bases
                .local
                .as_ref()
                .map(|base| base.join("Google").join("Chrome").join("User Data")),
        ),
        PrivacyApp::Edge => push_opt(
            &mut roots,
            bases
                .local
                .as_ref()
                .map(|base| base.join("Microsoft").join("Edge").join("User Data")),
        ),
        PrivacyApp::Brave => push_opt(
            &mut roots,
            bases.local.as_ref().map(|base| {
                base.join("BraveSoftware")
                    .join("Brave-Browser")
                    .join("User Data")
            }),
        ),
        PrivacyApp::Vivaldi => push_opt(
            &mut roots,
            bases.local.as_ref().map(|base| base.join("Vivaldi").join("User Data")),
        ),
        PrivacyApp::Firefox => push_opt(
            &mut roots,
            bases
                .roaming
                .as_ref()
                .map(|base| base.join("Mozilla").join("Firefox")),
        ),
        PrivacyApp::Opera => push_opt(
            &mut roots,
            bases
                .roaming
                .as_ref()
                .map(|base| base.join("Opera Software").join("Opera Stable")),
        ),
        PrivacyApp::Discord => {
            if let Some(base) = &bases.roaming {
                roots.push(base.join("discord"));
                roots.push(base.join("discordptb"));
                roots.push(base.join("discordcanary"));
            }
        }
        PrivacyApp::Slack => push_opt(
            &mut roots,
            bases.roaming.as_ref().map(|base| base.join("Slack")),
        ),
        PrivacyApp::Teams => push_opt(
            &mut roots,
            bases
                .roaming
                .as_ref()
                .map(|base| base.join("Microsoft").join("Teams")),
        ),
        PrivacyApp::Spotify => push_opt(
            &mut roots,
            bases.local.as_ref().map(|base| base.join("Spotify")),
        ),
        PrivacyApp::Steam => push_opt(
            &mut roots,
            bases.local.as_ref().map(|base| base.join("Steam")),
        ),
    }
    roots
}

fn subdirs(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let meta = fs::symlink_metadata(&path).ok()?;
            if crate::cleaner::is_link_like(&meta) || !meta.is_dir() {
                return None;
            }
            Some(path)
        })
        .collect();
    dirs.sort();
    dirs
}

/// Chromium profile folders: `Default` and `Profile N`.
fn chromium_profiles(user_data: &Path) -> Vec<PathBuf> {
    subdirs(user_data)
        .into_iter()
        .filter(|path| {
            path.file_name()
                .map(|name| {
                    let name = name.to_string_lossy();
                    name == "Default" || name.starts_with("Profile ")
                })
                .unwrap_or(false)
        })
        .collect()
}

/// Firefox profile folders below `<Firefox>\Profiles`.
fn firefox_profiles(firefox_root: &Path) -> Vec<PathBuf> {
    subdirs(&firefox_root.join("Profiles"))
}

fn rules_with(bases: &Bases, app: PrivacyApp, category: PrivacyCategory) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if !app.supports(category) {
        return paths;
    }
    for root in app_roots(bases, app) {
        if app.is_chromium_browser() {
            for profile in chromium_profiles(&root) {
                match category {
                    PrivacyCategory::Cache => {
                        for name in ["Cache", "Code Cache", "GPUCache"] {
                            paths.push(profile.join(name));
                        }
                    }
                    PrivacyCategory::Cookies => {
                        let network = profile.join("Network");
                        paths.push(network.join("Cookies"));
                        paths.push(network.join("Cookies-journal"));
                    }
                    PrivacyCategory::History => {
                        paths.push(profile.join("History"));
                        paths.push(profile.join("History-journal"));
                    }
                }
            }
        } else if app == PrivacyApp::Firefox {
            for profile in firefox_profiles(&root) {
                match category {
                    PrivacyCategory::Cache => paths.push(profile.join("cache2")),
                    PrivacyCategory::Cookies => {
                        for name in ["cookies.sqlite", "cookies.sqlite-wal", "cookies.sqlite-shm"] {
                            paths.push(profile.join(name));
                        }
                    }
                    PrivacyCategory::History => {
                        for name in ["places.sqlite", "places.sqlite-wal", "places.sqlite-shm"] {
                            paths.push(profile.join(name));
                        }
                    }
                }
            }
        } else if app == PrivacyApp::Opera {
            match category {
                PrivacyCategory::Cache => {
                    for name in ["Cache", "Code Cache", "GPUCache"] {
                        paths.push(root.join(name));
                    }
                }
                PrivacyCategory::Cookies => {
                    let network = root.join("Network");
                    paths.push(network.join("Cookies"));
                    paths.push(network.join("Cookies-journal"));
                }
                PrivacyCategory::History => {
                    paths.push(root.join("History"));
                    paths.push(root.join("History-journal"));
                }
            }
        } else if app.is_electron_app() {
            match category {
                PrivacyCategory::Cache => {
                    let cache_dirs: &[&[&str]] = match app {
                        PrivacyApp::Slack => &[
                            &["Cache"],
                            &["Code Cache"],
                            &["GPUCache"],
                            &["Service Worker", "CacheStorage"],
                        ],
                        _ => &[&["Cache"], &["Code Cache"], &["GPUCache"]],
                    };
                    for parts in cache_dirs {
                        let mut path = root.clone();
                        for part in *parts {
                            path.push(part);
                        }
                        paths.push(path);
                    }
                }
                PrivacyCategory::Cookies => {
                    paths.push(root.join("Cookies"));
                    paths.push(root.join("Cookies-journal"));
                }
                PrivacyCategory::History => {}
            }
        } else if app == PrivacyApp::Spotify {
            if category == PrivacyCategory::Cache {
                paths.push(root.join("Storage"));
            }
        } else if app == PrivacyApp::Steam && category == PrivacyCategory::Cookies {
            paths.push(root.join("htmlcache"));
        }
    }
    paths
}

/// Data paths for one app and category on this PC.
pub fn rules(app: PrivacyApp, category: PrivacyCategory) -> Vec<PathBuf> {
    rules_with(&bases(), app, category)
}

fn push_error(errors: &mut Vec<String>, message: String) {
    if errors.len() < MAX_ERRORS {
        errors.push(message);
    }
}

fn scan_paths(paths: &[PathBuf]) -> ScanResult {
    let start = Instant::now();
    let mut total = ScanResult::default();
    for path in paths {
        let meta = match fs::symlink_metadata(path) {
            Ok(meta) => meta,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => {
                total.skipped = total.skipped.saturating_add(1);
                push_error(&mut total.errors, format!("{}: {error}", path.display()));
                continue;
            }
        };
        if crate::cleaner::is_link_like(&meta) {
            total.skipped = total.skipped.saturating_add(1);
            continue;
        }
        if meta.is_dir() {
            let part = crate::cleaner::scan_directory(path);
            total.bytes = total.bytes.saturating_add(part.bytes);
            total.files = total.files.saturating_add(part.files);
            total.dirs = total.dirs.saturating_add(part.dirs);
            total.skipped = total.skipped.saturating_add(part.skipped);
            for error in part.errors {
                push_error(&mut total.errors, error);
            }
        } else if meta.is_file() {
            total.files = total.files.saturating_add(1);
            total.bytes = total.bytes.saturating_add(meta.len());
        }
    }
    total.elapsed_ms = start.elapsed().as_millis() as u64;
    total
}

fn clean_paths(paths: &[PathBuf]) -> CleanResult {
    let start = Instant::now();
    let mut total = CleanResult::default();
    for path in paths {
        let meta = match fs::symlink_metadata(path) {
            Ok(meta) => meta,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => {
                total.skipped = total.skipped.saturating_add(1);
                push_error(&mut total.errors, format!("{}: {error}", path.display()));
                continue;
            }
        };
        if crate::cleaner::is_link_like(&meta) {
            total.skipped = total.skipped.saturating_add(1);
            continue;
        }
        if meta.is_dir() {
            let part = crate::appcache::clean_root_contents(path);
            total.bytes_freed = total.bytes_freed.saturating_add(part.bytes_freed);
            total.files_deleted = total.files_deleted.saturating_add(part.files_deleted);
            total.dirs_deleted = total.dirs_deleted.saturating_add(part.dirs_deleted);
            total.skipped = total.skipped.saturating_add(part.skipped);
            for error in part.errors {
                push_error(&mut total.errors, error);
            }
        } else if meta.is_file() {
            let len = meta.len();
            if crate::appcache::remove_file_with_retry(path, &meta) {
                total.files_deleted = total.files_deleted.saturating_add(1);
                total.bytes_freed = total.bytes_freed.saturating_add(len);
            } else {
                total.skipped = total.skipped.saturating_add(1);
                push_error(
                    &mut total.errors,
                    format!("Could not delete {} (it may be in use)", path.display()),
                );
            }
        } else {
            total.skipped = total.skipped.saturating_add(1);
        }
    }
    total.elapsed_ms = start.elapsed().as_millis() as u64;
    total
}

/// Measure one app and category without changing anything.
pub fn scan(app: PrivacyApp, category: PrivacyCategory) -> ScanResult {
    scan_paths(&rules(app, category))
}

/// Clear one app and category. Only the built-in rule paths are touched.
pub fn clean(app: PrivacyApp, category: PrivacyCategory) -> CleanResult {
    clean_paths(&rules(app, category))
}

fn app_installed(bases: &Bases, app: PrivacyApp) -> bool {
    app_roots(bases, app).iter().any(|root| {
        fs::symlink_metadata(root)
            .map(|meta| meta.is_dir() && !crate::cleaner::is_link_like(&meta))
            .unwrap_or(false)
    })
}

/// Catalog apps whose data folders exist on this PC.
pub fn installed_apps() -> Vec<PrivacyApp> {
    let bases = bases();
    PrivacyApp::ALL
        .into_iter()
        .filter(|app| app_installed(&bases, *app))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct Fake {
        local: PathBuf,
        roaming: PathBuf,
        _guard: Guard,
    }

    struct Guard;

    impl Drop for Guard {
        fn drop(&mut self) {
            TEST_BASES.with(|slot| *slot.borrow_mut() = None);
        }
    }

    impl Fake {
        fn new(label: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let root = std::env::temp_dir().join(format!(
                "ferrite-privacy-test-{}-{}-{}",
                label,
                std::process::id(),
                nanos
            ));
            let local = root.join("Local");
            let roaming = root.join("Roaming");
            fs::create_dir_all(&local).expect("create local base");
            fs::create_dir_all(&roaming).expect("create roaming base");
            TEST_BASES.with(|slot| {
                *slot.borrow_mut() = Some(Bases {
                    local: Some(local.clone()),
                    roaming: Some(roaming.clone()),
                })
            });
            Self {
                local,
                roaming,
                _guard: Guard,
            }
        }

        fn bases(&self) -> Bases {
            Bases {
                local: Some(self.local.clone()),
                roaming: Some(self.roaming.clone()),
            }
        }
    }

    fn write(path: &Path, bytes: &[u8]) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent");
        }
        fs::File::create(path)
            .and_then(|mut file| file.write_all(bytes))
            .expect("write file");
    }

    #[test]
    fn catalog_ids_are_unique_and_supported_categories_are_consistent() {
        let mut ids = std::collections::HashSet::new();
        for app in PrivacyApp::ALL {
            assert!(ids.insert(app.id()));
            assert!(PrivacyCategory::ALL.iter().any(|category| app.supports(*category)));
            assert!(!app.note().is_empty());
        }
        assert!(!PrivacyApp::Spotify.supports(PrivacyCategory::Cookies));
        assert!(!PrivacyApp::Steam.supports(PrivacyCategory::Cache));
        assert!(PrivacyApp::Steam.supports(PrivacyCategory::Cookies));
        assert!(!PrivacyApp::Steam.supports(PrivacyCategory::History));
        assert!(PrivacyApp::Chrome.supports(PrivacyCategory::History));
        assert!(PrivacyApp::Discord.supports(PrivacyCategory::Cookies));
        assert!(!PrivacyApp::Discord.supports(PrivacyCategory::History));
    }

    #[test]
    fn chromium_rules_scan_and_clean_profiles_but_keep_folders() {
        let fake = Fake::new("chromium");
        let bases = fake.bases();
        let user_data = fake.local.join("Google").join("Chrome").join("User Data");
        let profile = user_data.join("Default");
        write(&profile.join("Cache").join("Cache_Data").join("entry.bin"), b"12345");
        write(&profile.join("Network").join("Cookies"), b"cookie-data");
        write(&profile.join("History"), b"history-data");
        // A stray file in User Data must not be treated as a profile.
        write(&user_data.join("Local State"), b"state");

        let cache_rules = rules_with(&bases, PrivacyApp::Chrome, PrivacyCategory::Cache);
        assert!(cache_rules.contains(&profile.join("Cache")));
        assert!(!cache_rules.iter().any(|path| path.ends_with("Local State")));

        let cookie_rules = rules_with(&bases, PrivacyApp::Chrome, PrivacyCategory::Cookies);
        assert!(cookie_rules.contains(&profile.join("Network").join("Cookies")));
        let history_rules = rules_with(&bases, PrivacyApp::Chrome, PrivacyCategory::History);
        assert!(history_rules.contains(&profile.join("History")));

        let cache_scan = scan_paths(&cache_rules);
        assert_eq!(cache_scan.bytes, 5);
        let cookie_scan = scan_paths(&cookie_rules);
        assert_eq!(cookie_scan.bytes, 11);

        let cleaned_cookies = clean_paths(&cookie_rules);
        assert_eq!(cleaned_cookies.files_deleted, 1);
        assert!(!profile.join("Network").join("Cookies").exists());
        assert!(profile.is_dir());

        let cleaned_cache = clean_paths(&cache_rules);
        assert_eq!(cleaned_cache.files_deleted, 1);
        assert_eq!(cleaned_cache.bytes_freed, 5);
        assert!(profile.join("Cache").is_dir());
        assert!(!profile.join("Cache").join("Cache_Data").join("entry.bin").exists());

        let cleaned_history = clean_paths(&history_rules);
        assert_eq!(cleaned_history.files_deleted, 1);
        assert!(!profile.join("History").exists());
        assert!(user_data.join("Local State").exists());
    }

    #[test]
    fn firefox_rules_use_profile_folders_and_skip_unsupported_categories() {
        let fake = Fake::new("firefox");
        let profile = fake
            .roaming
            .join("Mozilla")
            .join("Firefox")
            .join("Profiles")
            .join("abcd.default");
        write(&profile.join("cache2").join("entries").join("data"), b"cache");
        write(&profile.join("cookies.sqlite"), b"cookies");
        write(&profile.join("places.sqlite"), b"places");

        assert!(rules_with(&fake.bases(), PrivacyApp::Firefox, PrivacyCategory::Cache)
            .contains(&profile.join("cache2")));
        assert!(rules_with(&fake.bases(), PrivacyApp::Firefox, PrivacyCategory::Cookies)
            .contains(&profile.join("cookies.sqlite")));
        assert!(rules_with(&fake.bases(), PrivacyApp::Firefox, PrivacyCategory::History)
            .contains(&profile.join("places.sqlite")));
        assert!(
            rules_with(&fake.bases(), PrivacyApp::Spotify, PrivacyCategory::Cookies).is_empty()
        );

        let apps = installed_apps();
        assert!(apps.contains(&PrivacyApp::Firefox));
        assert!(!apps.contains(&PrivacyApp::Chrome));
    }

    #[test]
    fn electron_opera_spotify_and_steam_rules() {
        let fake = Fake::new("others");
        let bases = fake.bases();

        let discord = fake.roaming.join("discord");
        write(&discord.join("Cache").join("entry"), b"123");
        write(&discord.join("Cookies"), b"cookie");
        let slack = fake.roaming.join("Slack");
        write(
            &slack.join("Service Worker").join("CacheStorage").join("blob"),
            b"slack",
        );
        let opera = fake.roaming.join("Opera Software").join("Opera Stable");
        write(&opera.join("History"), b"history");
        write(&opera.join("Network").join("Cookies"), b"cookie");
        let spotify = fake.local.join("Spotify");
        write(&spotify.join("Storage").join("track"), b"track");
        let steam = fake.local.join("Steam");
        write(&steam.join("htmlcache").join("Cache").join("web"), b"web");

        assert!(rules_with(&bases, PrivacyApp::Discord, PrivacyCategory::Cache)
            .contains(&discord.join("Cache")));
        assert!(rules_with(&bases, PrivacyApp::Discord, PrivacyCategory::Cookies)
            .contains(&discord.join("Cookies")));
        assert!(rules_with(&bases, PrivacyApp::Discord, PrivacyCategory::History).is_empty());
        assert!(rules_with(&bases, PrivacyApp::Slack, PrivacyCategory::Cache)
            .iter()
            .any(|path| path.ends_with("CacheStorage")));
        assert!(rules_with(&bases, PrivacyApp::Opera, PrivacyCategory::History)
            .contains(&opera.join("History")));
        assert!(rules_with(&bases, PrivacyApp::Opera, PrivacyCategory::Cookies)
            .contains(&opera.join("Network").join("Cookies")));
        assert!(rules_with(&bases, PrivacyApp::Spotify, PrivacyCategory::Cache)
            .contains(&spotify.join("Storage")));
        assert!(rules_with(&bases, PrivacyApp::Steam, PrivacyCategory::Cache).is_empty());
        assert!(rules_with(&bases, PrivacyApp::Steam, PrivacyCategory::Cookies)
            .contains(&steam.join("htmlcache")));

        let cache_rules = rules_with(&bases, PrivacyApp::Discord, PrivacyCategory::Cache);
        assert_eq!(scan_paths(&cache_rules).bytes, 3);
        let clean = clean_paths(&cache_rules);
        assert_eq!(clean.files_deleted, 1);
        assert!(discord.join("Cache").is_dir());
        assert!(discord.join("Cookies").exists());

        let apps = installed_apps();
        assert!(apps.contains(&PrivacyApp::Discord));
        assert!(apps.contains(&PrivacyApp::Slack));
        assert!(apps.contains(&PrivacyApp::Opera));
        assert!(apps.contains(&PrivacyApp::Spotify));
        assert!(apps.contains(&PrivacyApp::Steam));
        assert!(!apps.contains(&PrivacyApp::Teams));
    }
}
