//! Installer and application cache cleanup for the Files page.
//!
//! Each cache is a fixed folder inside a Windows known folder. Cleaning
//! removes only the contents of that folder, skips links and locked files,
//! and never touches any other location.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::cleaner::{CleanResult, ScanResult};

const MAX_DEPTH: usize = 64;
const MAX_ERRORS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppCache {
    InetCache,
    CrashDumps,
    EdgeCache,
    ChromeCache,
    NvidiaShaderCache,
    BraveCache,
    VivaldiCache,
    OperaCache,
    EpicCache,
    UbisoftCache,
    BattleNetCache,
    DownloadedInstallations,
    UserPackageCache,
    MachinePackageCache,
}

impl AppCache {
    pub const ALL: [AppCache; 14] = [
        AppCache::InetCache,
        AppCache::CrashDumps,
        AppCache::EdgeCache,
        AppCache::ChromeCache,
        AppCache::NvidiaShaderCache,
        AppCache::BraveCache,
        AppCache::VivaldiCache,
        AppCache::OperaCache,
        AppCache::EpicCache,
        AppCache::UbisoftCache,
        AppCache::BattleNetCache,
        AppCache::DownloadedInstallations,
        AppCache::UserPackageCache,
        AppCache::MachinePackageCache,
    ];

    pub fn id(self) -> &'static str {
        match self {
            AppCache::InetCache => "inet-cache",
            AppCache::CrashDumps => "crash-dumps",
            AppCache::EdgeCache => "edge-cache",
            AppCache::ChromeCache => "chrome-cache",
            AppCache::NvidiaShaderCache => "nvidia-shader-cache",
            AppCache::BraveCache => "brave-cache",
            AppCache::VivaldiCache => "vivaldi-cache",
            AppCache::OperaCache => "opera-cache",
            AppCache::EpicCache => "epic-cache",
            AppCache::UbisoftCache => "ubisoft-cache",
            AppCache::BattleNetCache => "battlenet-cache",
            AppCache::DownloadedInstallations => "downloaded-installations",
            AppCache::UserPackageCache => "user-package-cache",
            AppCache::MachinePackageCache => "machine-package-cache",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            AppCache::InetCache => "Windows internet cache",
            AppCache::CrashDumps => "Crash dumps",
            AppCache::EdgeCache => "Microsoft Edge cache",
            AppCache::ChromeCache => "Google Chrome cache",
            AppCache::NvidiaShaderCache => "NVIDIA shader cache",
            AppCache::BraveCache => "Brave cache",
            AppCache::VivaldiCache => "Vivaldi cache",
            AppCache::OperaCache => "Opera cache",
            AppCache::EpicCache => "Epic Games Launcher cache",
            AppCache::UbisoftCache => "Ubisoft Connect cache",
            AppCache::BattleNetCache => "Battle.net cache",
            AppCache::DownloadedInstallations => "Downloaded installers (ClickOnce)",
            AppCache::UserPackageCache => "Per-user installer package cache",
            AppCache::MachinePackageCache => "Machine installer package cache",
        }
    }

    pub fn note(self) -> &'static str {
        match self {
            AppCache::InetCache => "Temporary internet files. Safe to clear; Windows and apps rebuild them.",
            AppCache::CrashDumps => "Error-report crash dumps. Not needed after troubleshooting.",
            AppCache::EdgeCache => "Compiled web cache. Open web pages may load more slowly once.",
            AppCache::ChromeCache => "Compiled web cache. Open web pages may load more slowly once.",
            AppCache::NvidiaShaderCache => "NVIDIA DirectX shader cache. Games rebuild shaders at the next launch.",
            AppCache::BraveCache => "Compiled web cache. Open web pages may load more slowly once.",
            AppCache::VivaldiCache => "Compiled web cache. Open web pages may load more slowly once.",
            AppCache::OperaCache => "Compiled web cache. Open web pages may load more slowly once.",
            AppCache::EpicCache => "Launcher web cache. Epic Games Launcher downloads it again when needed.",
            AppCache::UbisoftCache => "Launcher cache. Ubisoft Connect rebuilds it at the next start.",
            AppCache::BattleNetCache => "Launcher cache. Battle.net rebuilds it at the next start.",
            AppCache::DownloadedInstallations => "Saved installer packages from ClickOnce apps. Repair or update may need to download them again.",
            AppCache::UserPackageCache => "Installer packages kept for app repair and updates. Keep unless you need the space.",
            AppCache::MachinePackageCache => "All-users installer packages kept for app repair and updates. Keep unless you need the space.",
        }
    }

    pub fn requires_admin(self) -> bool {
        matches!(self, AppCache::MachinePackageCache)
    }

    /// Base folder marker and relative path segments below it.
    fn parts(self) -> (&'static str, &'static [&'static str]) {
        match self {
            AppCache::InetCache => ("local", &["Microsoft", "Windows", "INetCache"]),
            AppCache::CrashDumps => ("local", &["CrashDumps"]),
            AppCache::EdgeCache => (
                "local",
                &["Microsoft", "Edge", "User Data", "Default", "Cache"],
            ),
            AppCache::ChromeCache => (
                "local",
                &["Google", "Chrome", "User Data", "Default", "Cache"],
            ),
            AppCache::NvidiaShaderCache => ("local", &["NVIDIA", "DXCache"]),
            AppCache::BraveCache => (
                "local",
                &["BraveSoftware", "Brave-Browser", "User Data", "Default", "Cache"],
            ),
            AppCache::VivaldiCache => ("local", &["Vivaldi", "User Data", "Default", "Cache"]),
            AppCache::OperaCache => ("local", &["Opera Software", "Opera Stable", "Cache"]),
            AppCache::EpicCache => ("local", &["EpicGamesLauncher", "Saved", "webcache"]),
            AppCache::UbisoftCache => ("local", &["Ubisoft Game Launcher", "cache"]),
            AppCache::BattleNetCache => ("local", &["Battle.net", "Cache"]),
            AppCache::DownloadedInstallations => ("local", &["Downloaded Installations"]),
            AppCache::UserPackageCache => ("local", &["Package Cache"]),
            AppCache::MachinePackageCache => ("programdata", &["Package Cache"]),
        }
    }

    /// Resolve the cache folder with Windows known-folder APIs.
    pub fn root(self) -> Option<PathBuf> {
        #[cfg(all(windows, test))]
        {
            if let Some(root) = test_root(self) {
                return Some(root);
            }
        }
        let (base_marker, parts) = self.parts();
        #[cfg(windows)]
        let base = match base_marker {
            "local" => crate::winutil::known_folder(
                &windows::Win32::UI::Shell::FOLDERID_LocalAppData,
            ),
            _ => crate::winutil::known_folder(&windows::Win32::UI::Shell::FOLDERID_ProgramData),
        };
        #[cfg(not(windows))]
        let base = {
            let _ = base_marker;
            std::env::var_os("LOCALAPPDATA")
                .or_else(|| std::env::var_os("USERPROFILE"))
                .map(PathBuf::from)
        };
        let mut root = base?;
        for part in parts {
            root.push(part);
        }
        Some(root)
    }
}

#[cfg(all(windows, test))]
thread_local! {
    static TEST_ROOTS: std::cell::RefCell<std::collections::HashMap<&'static str, PathBuf>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

#[cfg(all(windows, test))]
fn test_root(cache: AppCache) -> Option<PathBuf> {
    TEST_ROOTS.with(|roots| roots.borrow().get(cache.id()).cloned())
}

#[cfg(all(windows, test))]
struct TestRootGuard;

#[cfg(all(windows, test))]
impl Drop for TestRootGuard {
    fn drop(&mut self) {
        TEST_ROOTS.with(|roots| roots.borrow_mut().clear());
    }
}

#[cfg(all(windows, test))]
fn set_test_root(cache: AppCache, root: PathBuf) -> TestRootGuard {
    TEST_ROOTS.with(|roots| {
        roots.borrow_mut().insert(cache.id(), root);
    });
    TestRootGuard
}

/// Measure one cache folder without changing it.
pub fn scan_cache(cache: AppCache) -> ScanResult {
    match cache.root() {
        Some(root) => crate::cleaner::scan_directory(&root),
        None => ScanResult {
            skipped: 1,
            errors: vec![format!("Could not resolve the folder for {}.", cache.name())],
            ..ScanResult::default()
        },
    }
}

/// Delete the contents of one cache folder, keeping the folder itself.
pub fn clean_cache(cache: AppCache) -> CleanResult {
    let Some(root) = cache.root() else {
        return CleanResult {
            skipped: 1,
            errors: vec![format!("Could not resolve the folder for {}.", cache.name())],
            ..CleanResult::default()
        };
    };
    clean_root_contents(&root)
}

fn push_error(result: &mut CleanResult, message: String) {
    if result.errors.len() < MAX_ERRORS {
        result.errors.push(message);
    }
}

pub(crate) fn clean_root_contents(root: &Path) -> CleanResult {
    let start = std::time::Instant::now();
    let mut result = CleanResult::default();
    match fs::symlink_metadata(root) {
        Ok(meta) => {
            if crate::cleaner::is_link_like(&meta) || !meta.is_dir() {
                result.skipped = 1;
                result
                    .errors
                    .push(format!("Not a regular folder: {}", root.display()));
                result.elapsed_ms = start.elapsed().as_millis() as u64;
                return result;
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            result.elapsed_ms = start.elapsed().as_millis() as u64;
            return result;
        }
        Err(error) => {
            result.skipped = 1;
            result
                .errors
                .push(format!("Could not open {}: {error}", root.display()));
            result.elapsed_ms = start.elapsed().as_millis() as u64;
            return result;
        }
    }
    clean_entries(root, &mut result, 0);
    result.elapsed_ms = start.elapsed().as_millis() as u64;
    result
}

fn clean_entries(dir: &Path, result: &mut CleanResult, depth: usize) {
    if depth > MAX_DEPTH {
        result.skipped = result.skipped.saturating_add(1);
        push_error(result, format!("Folder nesting is too deep: {}", dir.display()));
        return;
    }
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) => {
            result.skipped = result.skipped.saturating_add(1);
            push_error(result, format!("Could not read {}: {error}", dir.display()));
            return;
        }
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                result.skipped = result.skipped.saturating_add(1);
                push_error(
                    result,
                    format!("Could not read an item in {}: {error}", dir.display()),
                );
                continue;
            }
        };
        let path = entry.path();
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(error) => {
                if error.kind() != io::ErrorKind::NotFound {
                    result.skipped = result.skipped.saturating_add(1);
                    push_error(result, format!("Could not inspect {}: {error}", path.display()));
                }
                continue;
            }
        };
        if crate::cleaner::is_link_like(&meta) {
            // Never follow links, junctions, or other reparse points.
            result.skipped = result.skipped.saturating_add(1);
            continue;
        }
        if meta.is_dir() {
            clean_entries(&path, result, depth + 1);
            match fs::remove_dir(&path) {
                Ok(()) => result.dirs_deleted = result.dirs_deleted.saturating_add(1),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => {
                    result.skipped = result.skipped.saturating_add(1);
                    push_error(
                        result,
                        format!("Could not remove {}: {error}", path.display()),
                    );
                }
            }
        } else if meta.is_file() {
            let len = meta.len();
            if remove_file_with_retry(&path, &meta) {
                result.files_deleted = result.files_deleted.saturating_add(1);
                result.bytes_freed = result.bytes_freed.saturating_add(len);
            } else {
                result.skipped = result.skipped.saturating_add(1);
                push_error(result, format!("Could not delete {}", path.display()));
            }
        } else {
            result.skipped = result.skipped.saturating_add(1);
        }
    }
}

pub(crate) fn remove_file_with_retry(path: &Path, meta: &fs::Metadata) -> bool {
    if fs::remove_file(path).is_ok() {
        return true;
    }
    let mut permissions = meta.permissions();
    if permissions.readonly() {
        permissions.set_readonly(false);
        if fs::set_permissions(path, permissions).is_ok() {
            return fs::remove_file(path).is_ok();
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn cache_lists_have_unique_ids_and_roots() {
        let mut ids = std::collections::HashSet::new();
        for cache in AppCache::ALL {
            assert!(ids.insert(cache.id()));
            assert!(!cache.name().is_empty());
            assert!(!cache.note().is_empty());
        }
        for id in [
            "brave-cache",
            "vivaldi-cache",
            "opera-cache",
            "epic-cache",
            "ubisoft-cache",
            "battlenet-cache",
        ] {
            assert!(ids.contains(id), "missing cache {id}");
        }
        assert_eq!(AppCache::ALL.len(), 14);
        assert!(AppCache::ALL
            .iter()
            .all(|cache| !cache.requires_admin() || *cache == AppCache::MachinePackageCache));
    }

    #[cfg(windows)]
    #[test]
    fn scans_and_clears_a_cache_root_and_keeps_the_root() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "ferrite-cache-test-{}-{}",
            std::process::id(),
            nanos
        ));
        fs::create_dir_all(root.join("nested")).expect("create test root");
        let top = root.join("top.bin");
        let nested = root.join("nested").join("child.bin");
        fs::File::create(&top)
            .and_then(|mut file| file.write_all(b"cache"))
            .expect("write top file");
        fs::File::create(&nested)
            .and_then(|mut file| file.write_all(b"cache"))
            .expect("write nested file");

        let _guard = set_test_root(AppCache::InetCache, root.clone());
        let scan = scan_cache(AppCache::InetCache);
        assert_eq!(scan.files, 2);
        assert_eq!(scan.bytes, 10);

        let clean = clean_cache(AppCache::InetCache);
        assert_eq!(clean.files_deleted, 2);
        assert_eq!(clean.bytes_freed, 10);
        assert!(root.is_dir());
        assert!(!top.exists());
        assert!(!nested.exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn clean_cache_does_not_follow_directory_junctions() {
        use std::os::windows::process::CommandExt;
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "ferrite-cache-junction-test-{}-{}",
            std::process::id(),
            nanos
        ));
        let cache = root.join("cache");
        let outside = root.join("outside");
        fs::create_dir_all(&cache).expect("create cache dir");
        fs::create_dir_all(&outside).expect("create outside dir");
        fs::File::create(cache.join("keep.txt"))
            .and_then(|mut file| file.write_all(b"cache"))
            .expect("write cache file");
        fs::File::create(outside.join("victim.txt"))
            .and_then(|mut file| file.write_all(b"victim"))
            .expect("write outside file");
        let link = cache.join("link");
        let status = std::process::Command::new("cmd.exe")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&outside)
            .creation_flags(0x0800_0000)
            .status()
            .expect("run mklink");
        assert!(status.success(), "could not create test junction");

        let scan = crate::cleaner::scan_directory(&cache);
        assert_eq!(scan.bytes, 5, "scan must not enter the junction");
        let clean = clean_root_contents(&cache);
        assert_eq!(clean.files_deleted, 1);
        assert!(!cache.join("keep.txt").exists());
        assert!(outside.join("victim.txt").exists(), "junction target must stay intact");
        assert!(cache.is_dir());
        assert!(clean.skipped >= 1);

        let _ = fs::remove_dir(&link);
        let _ = fs::remove_dir_all(&root);
    }
}
