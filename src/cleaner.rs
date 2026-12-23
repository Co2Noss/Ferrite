//! Safe temporary-file and cache cleanup.
//!
//! Scanning and cleaning never follow symlinks or reparse points (junctions),
//! never delete the category root itself, refuse obviously protected folders
//! such as drive roots, the Windows folder, or user profile folders (including
//! any subfolder of them that is not a built-in cleanup location), and skip
//! locked or inaccessible items instead of failing.

#[cfg(not(windows))]
use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Maximum number of detailed error strings kept per scan or clean run.
pub const MAX_ERROR_SAMPLES: usize = 8;
const MAX_RECURSION_DEPTH: usize = 64;

/// Built-in cleanup locations. The first two are the core targets; the rest
/// are optional caches that Windows rebuilds automatically.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CleanCategory {
    UserTemp,
    WindowsTemp,
    WindowsUpdateCache,
    Prefetch,
    ShaderCache,
}

impl CleanCategory {
    pub const ALL: [CleanCategory; 5] = [
        CleanCategory::UserTemp,
        CleanCategory::WindowsTemp,
        CleanCategory::WindowsUpdateCache,
        CleanCategory::Prefetch,
        CleanCategory::ShaderCache,
    ];

    /// Stable identifier used internally and in logs.
    pub fn id(self) -> &'static str {
        match self {
            CleanCategory::UserTemp => "user-temp",
            CleanCategory::WindowsTemp => "windows-temp",
            CleanCategory::WindowsUpdateCache => "windows-update-cache",
            CleanCategory::Prefetch => "prefetch",
            CleanCategory::ShaderCache => "shader-cache",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            CleanCategory::UserTemp => "User Temp",
            CleanCategory::WindowsTemp => "Windows Temp",
            CleanCategory::WindowsUpdateCache => "Windows Update Cache",
            CleanCategory::Prefetch => "Prefetch",
            CleanCategory::ShaderCache => "DirectX / GPU Shader Cache",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            CleanCategory::UserTemp => "Temporary files created by your apps and Windows.",
            CleanCategory::WindowsTemp => "System-wide temporary files in C:\\Windows\\Temp.",
            CleanCategory::WindowsUpdateCache => {
                "Downloaded Windows Update files in SoftwareDistribution\\Download."
            }
            CleanCategory::Prefetch => "Windows startup and application prefetch data.",
            CleanCategory::ShaderCache => {
                "Compiled DirectX / GPU shader cache for the current user (D3DSCache)."
            }
        }
    }

    /// Safety note shown on the category card.
    pub fn note(self) -> &'static str {
        match self {
            CleanCategory::UserTemp => "Always safe to clean. Files in use are skipped.",
            CleanCategory::WindowsTemp => {
                "Requires Administrator. In-use system files are skipped."
            }
            CleanCategory::WindowsUpdateCache => {
                "Requires Administrator. Do not clean while updates are installing. Windows downloads needed files again; locked files are skipped."
            }
            CleanCategory::Prefetch => {
                "Requires Administrator. Windows rebuilds this cache; the next few app launches may be slightly slower."
            }
            CleanCategory::ShaderCache => {
                "Safe to clean. Games and apps rebuild shaders at the next launch."
            }
        }
    }

    /// True when deleting this category requires an elevated process.
    pub fn requires_admin(self) -> bool {
        matches!(
            self,
            CleanCategory::WindowsTemp
                | CleanCategory::WindowsUpdateCache
                | CleanCategory::Prefetch
        )
    }

    /// Optional caches are off by default and are not needed for basic cleanup.
    pub fn is_optional(self) -> bool {
        matches!(
            self,
            CleanCategory::WindowsUpdateCache
                | CleanCategory::Prefetch
                | CleanCategory::ShaderCache
        )
    }

    /// Resolve the root folder for this category from the current environment.
    pub fn root(self) -> Option<PathBuf> {
        match self {
            CleanCategory::UserTemp => {
                #[cfg(windows)]
                {
                    local_app_data().map(|d| d.join("Temp"))
                }
                #[cfg(not(windows))]
                {
                    Some(env::temp_dir())
                }
            }
            CleanCategory::WindowsTemp => windows_directory().map(|d| d.join("Temp")),
            CleanCategory::WindowsUpdateCache => {
                windows_directory().map(|d| d.join("SoftwareDistribution").join("Download"))
            }
            CleanCategory::Prefetch => windows_directory().map(|d| d.join("Prefetch")),
            CleanCategory::ShaderCache => local_app_data().map(|d| d.join("D3DSCache")),
        }
    }
}

#[cfg(not(windows))]
fn non_empty_env(name: &str) -> Option<PathBuf> {
    env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// Resolve a Windows known folder through the shell. Environment variables
/// are not consulted, so a corrupted environment cannot redirect cleanup.
#[cfg(windows)]
fn known_folder(folder: &windows::core::GUID) -> Option<PathBuf> {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{SHGetKnownFolderPath, KNOWN_FOLDER_FLAG};

    // SAFETY: `folder` is a valid known-folder ID. The call returns an
    // allocated, null-terminated UTF-16 string that is copied before
    // CoTaskMemFree releases it on the same path.
    let path = unsafe {
        let raw = SHGetKnownFolderPath(folder, KNOWN_FOLDER_FLAG(0), HANDLE::default()).ok()?;
        let text = if raw.is_null() {
            None
        } else {
            raw.to_string().ok()
        };
        CoTaskMemFree(Some(raw.0 as *const core::ffi::c_void));
        text
    }?;
    if path.is_empty() {
        None
    } else {
        Some(PathBuf::from(path))
    }
}

#[cfg(windows)]
fn windows_directory() -> Option<PathBuf> {
    known_folder(&windows::Win32::UI::Shell::FOLDERID_Windows)
}

#[cfg(not(windows))]
fn windows_directory() -> Option<PathBuf> {
    non_empty_env("SystemRoot").or_else(|| non_empty_env("WINDIR"))
}

#[cfg(windows)]
fn local_app_data() -> Option<PathBuf> {
    known_folder(&windows::Win32::UI::Shell::FOLDERID_LocalAppData)
}

#[cfg(not(windows))]
fn local_app_data() -> Option<PathBuf> {
    non_empty_env("LOCALAPPDATA").or_else(|| {
        non_empty_env("USERPROFILE").map(|p| p.join("AppData").join("Local"))
    })
}

#[cfg(windows)]
fn user_profile() -> Option<PathBuf> {
    known_folder(&windows::Win32::UI::Shell::FOLDERID_Profile)
}

#[cfg(not(windows))]
fn user_profile() -> Option<PathBuf> {
    non_empty_env("USERPROFILE")
}

/// Result of measuring one cleanup location. Nothing is modified by a scan.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScanResult {
    pub bytes: u64,
    pub files: u64,
    pub dirs: u64,
    /// Items that could not be inspected (access denied, vanished, etc.).
    pub skipped: u64,
    /// A bounded sample of human-readable error messages.
    pub errors: Vec<String>,
    /// True when the category root does not exist on this system.
    pub missing: bool,
    pub elapsed_ms: u64,
}

impl ScanResult {
    pub fn is_empty(&self) -> bool {
        self.bytes == 0 && self.files == 0 && self.dirs == 0
    }
}

/// Result of deleting the contents of one cleanup location.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CleanResult {
    pub bytes_freed: u64,
    pub files_deleted: u64,
    pub dirs_deleted: u64,
    /// Items (files, folders, or reparse entries) left in place.
    pub skipped: u64,
    pub errors: Vec<String>,
    pub elapsed_ms: u64,
}

impl CleanResult {
    pub fn has_issues(&self) -> bool {
        self.skipped > 0 || !self.errors.is_empty()
    }
}

/// Measure a directory tree without changing it or following links.
pub fn scan_directory(root: &Path) -> ScanResult {
    let start = Instant::now();
    let mut result = ScanResult::default();

    match fs::symlink_metadata(root) {
        Ok(meta) => {
            if is_link_like(&meta) || !meta.is_dir() {
                result.skipped = 1;
                result.errors.push(format!(
                    "Not a regular folder: {}",
                    root.display()
                ));
                result.elapsed_ms = start.elapsed().as_millis() as u64;
                return result;
            }
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            result.missing = true;
            result.elapsed_ms = start.elapsed().as_millis() as u64;
            return result;
        }
        Err(err) => {
            result.skipped = 1;
            result.errors.push(format!(
                "Could not open {}: {}",
                root.display(),
                friendly_io_error(&err)
            ));
            result.elapsed_ms = start.elapsed().as_millis() as u64;
            return result;
        }
    }

    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        if depth > MAX_RECURSION_DEPTH {
            result.skipped += 1;
            push_error(
                &mut result.errors,
                format!("Folder nesting is too deep: {}", dir.display()),
            );
            continue;
        }

        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(err) => {
                if err.kind() != io::ErrorKind::NotFound {
                    result.skipped += 1;
                    push_error(
                        &mut result.errors,
                        format!("Could not read {}: {}", dir.display(), friendly_io_error(&err)),
                    );
                }
                continue;
            }
        };

        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(err) => {
                    result.skipped += 1;
                    push_error(
                        &mut result.errors,
                        format!("Could not read an item in {}: {}", dir.display(), friendly_io_error(&err)),
                    );
                    continue;
                }
            };
            let path = entry.path();
            let meta = match fs::symlink_metadata(&path) {
                Ok(meta) => meta,
                Err(err) => {
                    if err.kind() != io::ErrorKind::NotFound {
                        result.skipped += 1;
                        push_error(
                            &mut result.errors,
                            format!("Could not inspect {}: {}", path.display(), friendly_io_error(&err)),
                        );
                    }
                    continue;
                }
            };

            // Never follow symlinks or reparse points. They are neither counted nor traversed.
            if is_link_like(&meta) {
                continue;
            }
            let file_type = meta.file_type();
            if file_type.is_dir() {
                result.dirs = result.dirs.saturating_add(1);
                stack.push((path, depth + 1));
            } else if file_type.is_file() {
                result.files = result.files.saturating_add(1);
                result.bytes = result.bytes.saturating_add(meta.len());
            }
        }
    }

    result.elapsed_ms = start.elapsed().as_millis() as u64;
    result
}

/// Delete the *contents* of a directory tree, keeping the root folder itself.
///
/// Locked, in-use, or permission-denied items are counted in `skipped` and
/// left untouched. A bounded list of error messages is returned in `errors`.
pub fn clean_directory_contents(root: &Path) -> CleanResult {
    let start = Instant::now();
    let mut result = CleanResult::default();

    let canonical = match validate_cleanup_root(root) {
        Ok(path) => path,
        Err(message) => {
            result.skipped = 1;
            result.errors.push(message);
            result.elapsed_ms = start.elapsed().as_millis() as u64;
            return result;
        }
    };

    clean_dir_recursive(&canonical, &mut result, 0);
    result.elapsed_ms = start.elapsed().as_millis() as u64;
    result
}

/// Scan one built-in category.
pub fn scan_category(category: CleanCategory) -> ScanResult {
    let Some(root) = category.root() else {
        return ScanResult {
            skipped: 1,
            errors: vec![format!(
                "Could not resolve the folder for {}.",
                category.name()
            )],
            ..ScanResult::default()
        };
    };

    // A missing folder is reported as "Not found", not as an error.
    if let Err(err) = fs::symlink_metadata(&root) {
        if err.kind() == io::ErrorKind::NotFound {
            return ScanResult {
                missing: true,
                ..ScanResult::default()
            };
        }
    }

    match validate_cleanup_root(&root) {
        Ok(_) => scan_directory(&root),
        Err(message) => ScanResult {
            skipped: 1,
            errors: vec![message],
            ..ScanResult::default()
        },
    }
}

/// Clean one built-in category. Always call [`scan_category`] first and show
/// the measured size to the user before calling this.
pub fn clean_category(category: CleanCategory) -> CleanResult {
    match category.root() {
        Some(root) => clean_directory_contents(&root),
        None => CleanResult {
            skipped: 1,
            errors: vec![format!(
                "Could not resolve the folder for {}.",
                category.name()
            )],
            ..CleanResult::default()
        },
    }
}

fn clean_dir_recursive(dir: &Path, result: &mut CleanResult, depth: usize) {
    if depth > MAX_RECURSION_DEPTH {
        result.skipped += 1;
        push_error(
            &mut result.errors,
            format!("Folder nesting is too deep; left in place: {}", dir.display()),
        );
        return;
    }

    let read_dir = match fs::read_dir(dir) {
        Ok(read_dir) => read_dir,
        Err(err) => {
            if err.kind() != io::ErrorKind::NotFound {
                result.skipped += 1;
                push_error(
                    &mut result.errors,
                    format!("Could not open {}: {}", dir.display(), friendly_io_error(&err)),
                );
            }
            return;
        }
    };

    let mut entries = Vec::new();
    for entry in read_dir {
        match entry {
            Ok(entry) => entries.push(entry),
            Err(err) => {
                result.skipped += 1;
                push_error(
                    &mut result.errors,
                    format!("Could not read an item in {}: {}", dir.display(), friendly_io_error(&err)),
                );
            }
        }
    }

    for entry in entries {
        let path = entry.path();
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(err) => {
                if err.kind() != io::ErrorKind::NotFound {
                    result.skipped += 1;
                    push_error(
                        &mut result.errors,
                        format!("Could not inspect {}: {}", path.display(), friendly_io_error(&err)),
                    );
                }
                continue;
            }
        };

        // Delete links and junctions themselves without ever descending into them.
        if is_link_like(&meta) {
            match remove_link(&path) {
                Ok(()) => result.files_deleted = result.files_deleted.saturating_add(1),
                Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                Err(err) => {
                    result.skipped += 1;
                    push_error(
                        &mut result.errors,
                        format!("Skipped link {}: {}", path.display(), friendly_io_error(&err)),
                    );
                }
            }
            continue;
        }

        let file_type = meta.file_type();
        if file_type.is_dir() {
            clean_dir_recursive(&path, result, depth + 1);
            match fs::remove_dir(&path) {
                Ok(()) => result.dirs_deleted = result.dirs_deleted.saturating_add(1),
                Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                Err(err) => {
                    // Usually because a locked item inside could not be removed.
                    result.skipped += 1;
                    push_error(
                        &mut result.errors,
                        format!("Could not remove folder {}: {}", path.display(), friendly_io_error(&err)),
                    );
                }
            }
        } else if file_type.is_file() {
            let len = meta.len();
            match remove_file_force(&path) {
                Ok(()) => {
                    result.files_deleted = result.files_deleted.saturating_add(1);
                    result.bytes_freed = result.bytes_freed.saturating_add(len);
                }
                Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                Err(err) => {
                    result.skipped += 1;
                    push_error(
                        &mut result.errors,
                        format!("Skipped {}: {}", path.display(), friendly_io_error(&err)),
                    );
                }
            }
        }
    }
}

#[allow(clippy::permissions_set_readonly_false)] // Windows: clears FILE_ATTRIBUTE_READONLY only.
fn remove_file_force(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(first_error) => {
            // Clear the read-only attribute and try once more. Locked files still fail.
            let meta = match fs::symlink_metadata(path) {
                Ok(meta) => meta,
                Err(_) => return Err(first_error),
            };
            if meta.permissions().readonly() {
                let mut permissions = meta.permissions();
                #[cfg(windows)]
                {
                    permissions.set_readonly(false);
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    permissions.set_mode(permissions.mode() | 0o200);
                }
                let _ = fs::set_permissions(path, permissions);
                fs::remove_file(path)
            } else {
                Err(first_error)
            }
        }
    }
}

fn remove_link(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(file_error) => match fs::remove_dir(path) {
            Ok(()) => Ok(()),
            Err(dir_error) if dir_error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(_) => Err(file_error),
        },
    }
}

#[cfg(windows)]
pub(crate) fn is_link_like(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
    meta.file_type().is_symlink() || (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0)
}

#[cfg(not(windows))]
pub(crate) fn is_link_like(meta: &fs::Metadata) -> bool {
    meta.file_type().is_symlink()
}

fn validate_cleanup_root(root: &Path) -> Result<PathBuf, String> {
    if root.as_os_str().is_empty() {
        return Err("Refusing to clean an empty path.".to_string());
    }
    let meta = fs::symlink_metadata(root).map_err(|err| {
        format!("Could not open {}: {}", root.display(), friendly_io_error(&err))
    })?;
    if is_link_like(&meta) {
        return Err(format!(
            "Refusing to clean linked folder: {}",
            root.display()
        ));
    }
    if !meta.is_dir() {
        return Err(format!("Not a folder: {}", root.display()));
    }

    let canonical = fs::canonicalize(root).map_err(|err| {
        format!("Could not resolve {}: {}", root.display(), friendly_io_error(&err))
    })?;

    // Never clean a drive root or filesystem root.
    if canonical.parent().is_none() || root.parent().is_none() {
        return Err(format!(
            "Refusing to clean a drive or filesystem root: {}",
            root.display()
        ));
    }

    let protected = protected_roots();
    let allowed = allowed_cleanup_roots();
    if let Some(protected_root) = nested_protected_violation(&canonical, &protected, &allowed) {
        if same_path(&canonical, protected_root) {
            return Err(format!(
                "Refusing to clean protected folder: {}",
                root.display()
            ));
        }
        return Err(format!(
            "Refusing to clean {} because it is inside protected folder {}.",
            root.display(),
            protected_root.display()
        ));
    }

    Ok(canonical)
}

/// Returns the protected folder that contains `canonical`, unless `canonical`
/// is exactly one of the built-in cleanup locations. Equality with a protected
/// folder is also a violation.
fn nested_protected_violation<'a>(
    canonical: &Path,
    protected: &'a [PathBuf],
    allowed: &[PathBuf],
) -> Option<&'a Path> {
    let allowed_location = allowed.iter().any(|path| same_path(canonical, path));
    protected
        .iter()
        .find(|protected_root| {
            is_within(canonical, protected_root) && !allowed_location
        })
        .map(PathBuf::as_path)
}

/// True when `path` is `ancestor` itself or is nested below it.
fn is_within(path: &Path, ancestor: &Path) -> bool {
    path.ancestors().any(|candidate| same_path(candidate, ancestor))
}

/// Canonical paths of the built-in cleanup locations. These are the only
/// locations allowed to sit inside a protected folder (for example, User Temp
/// inside `AppData\Local`, or Windows Temp inside `%WINDIR%`).
fn allowed_cleanup_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let mut add = |path: PathBuf| {
        if let Ok(canonical) = fs::canonicalize(&path) {
            roots.push(canonical);
        }
    };

    if let Some(local) = local_app_data() {
        add(local.join("Temp"));
        add(local.join("D3DSCache"));
    }
    if let Some(profile) = user_profile() {
        let local = profile.join("AppData").join("Local");
        add(local.join("Temp"));
        add(local.join("D3DSCache"));
    }
    if let Some(windows) = windows_directory() {
        add(windows.join("Temp"));
        add(windows.join("SoftwareDistribution").join("Download"));
        add(windows.join("Prefetch"));
    }

    // Test-only: allow unique test folders created under the system temp
    // directory. This hook does not exist in production builds.
    #[cfg(test)]
    for test_root in test_extra_allowed_roots() {
        if !roots.iter().any(|root| same_path(root, &test_root)) {
            roots.push(test_root);
        }
    }

    roots
}

/// Folder paths that must never be cleaned, resolved from OS-known folders on
/// Windows and from environment variables on other hosts (for unit tests).
#[cfg(windows)]
fn protected_folder_paths() -> Vec<PathBuf> {
    use windows::Win32::UI::Shell::{
        FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_LocalAppData,
        FOLDERID_Music, FOLDERID_Pictures, FOLDERID_ProgramData, FOLDERID_ProgramFiles,
        FOLDERID_ProgramFilesX86, FOLDERID_Profile, FOLDERID_Public, FOLDERID_RoamingAppData,
        FOLDERID_Videos, FOLDERID_Windows,
    };

    let mut paths = Vec::new();
    for folder in [
        &FOLDERID_Windows,
        &FOLDERID_ProgramFiles,
        &FOLDERID_ProgramFilesX86,
        &FOLDERID_ProgramData,
        &FOLDERID_Profile,
        &FOLDERID_Public,
        &FOLDERID_LocalAppData,
        &FOLDERID_RoamingAppData,
        &FOLDERID_Desktop,
        &FOLDERID_Documents,
        &FOLDERID_Downloads,
        &FOLDERID_Pictures,
        &FOLDERID_Music,
        &FOLDERID_Videos,
    ] {
        if let Some(path) = known_folder(folder) {
            paths.push(path);
        }
    }
    if let Some(profile) = user_profile() {
        paths.push(profile.join("AppData"));
        paths.push(profile.join("AppData").join("Local"));
        paths.push(profile.join("AppData").join("Roaming"));
        if let Some(parent) = profile.parent() {
            paths.push(parent.to_path_buf());
        }
    }
    if let Some(windows) = windows_directory() {
        paths.push(windows.join("System32"));
        paths.push(windows.join("SysWOW64"));
        paths.push(windows.join("SoftwareDistribution"));
    }
    paths
}

#[cfg(not(windows))]
fn protected_folder_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    for variable in [
        "SystemRoot",
        "WINDIR",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramW6432",
        "ProgramData",
        "USERPROFILE",
        "PUBLIC",
        "LOCALAPPDATA",
        "APPDATA",
    ] {
        if let Some(value) = non_empty_env(variable) {
            paths.push(value.clone());
            if variable == "USERPROFILE" {
                paths.push(value.join("AppData"));
                paths.push(value.join("AppData").join("Local"));
                paths.push(value.join("AppData").join("Roaming"));
                for child in [
                    "Desktop",
                    "Documents",
                    "Downloads",
                    "Pictures",
                    "Music",
                    "Videos",
                ] {
                    paths.push(value.join(child));
                }
                if let Some(parent) = value.parent() {
                    paths.push(parent.to_path_buf());
                }
            }
        }
    }

    if let Some(windows) = windows_directory() {
        paths.push(windows.join("System32"));
        paths.push(windows.join("SysWOW64"));
        paths.push(windows.join("SoftwareDistribution"));
    }
    paths
}

fn protected_roots() -> Vec<PathBuf> {
    protected_folder_paths()
        .into_iter()
        .filter_map(|path| fs::canonicalize(path).ok())
        .collect()
}

#[cfg(test)]
thread_local! {
    static TEST_ALLOWED_ROOTS: std::cell::RefCell<Vec<PathBuf>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
fn test_extra_allowed_roots() -> Vec<PathBuf> {
    TEST_ALLOWED_ROOTS.with(|roots| roots.borrow().clone())
}

#[cfg(test)]
struct TestRootAllowance;

#[cfg(test)]
impl Drop for TestRootAllowance {
    fn drop(&mut self) {
        TEST_ALLOWED_ROOTS.with(|roots| roots.borrow_mut().clear());
    }
}

/// Test-only: let one unique `ferrite-cleaner-test-*` folder created directly
/// under the system temp directory pass the root guard for this thread. The
/// production guard has no such hook.
#[cfg(test)]
fn allow_test_root(root: &Path) -> TestRootAllowance {
    let canonical = fs::canonicalize(root).expect("canonicalize test root");
    let name = canonical
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    assert!(
        name.starts_with("ferrite-cleaner-test-"),
        "test root must be a unique Ferrite test folder"
    );
    let temp = fs::canonicalize(std::env::temp_dir()).expect("canonicalize temp dir");
    assert_eq!(
        canonical.parent(),
        Some(temp.as_path()),
        "test root must sit directly under the system temp directory"
    );
    TEST_ALLOWED_ROOTS.with(|roots| roots.borrow_mut().push(canonical));
    TestRootAllowance
}

fn same_path(a: &Path, b: &Path) -> bool {
    if cfg!(windows) {
        a.as_os_str().to_string_lossy().to_lowercase()
            == b.as_os_str().to_string_lossy().to_lowercase()
    } else {
        a == b
    }
}

fn push_error(errors: &mut Vec<String>, message: String) {
    if errors.len() < MAX_ERROR_SAMPLES {
        errors.push(message);
    }
}

fn friendly_io_error(err: &io::Error) -> String {
    match err.kind() {
        io::ErrorKind::PermissionDenied => {
            #[cfg(windows)]
            {
                if err.raw_os_error() == Some(32) {
                    return "in use by another process".to_string();
                }
            }
            "access denied".to_string()
        }
        io::ErrorKind::NotFound => "not found".to_string(),
        _ => err.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_test_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "ferrite-cleaner-test-{}-{}-{}",
            label,
            std::process::id(),
            nanos
        ));
        fs::create_dir_all(&dir).expect("create test dir");
        dir
    }

    fn write_file(path: &Path, bytes: usize) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent");
        }
        let mut file = fs::File::create(path).expect("create file");
        file.write_all(&vec![b'x'; bytes]).expect("write file");
    }

    #[test]
    fn scan_measures_then_clean_removes_contents_and_keeps_root() {
        let root = temp_test_dir("basic");
        let _allow = allow_test_root(&root);
        write_file(&root.join("a.tmp"), 100);
        write_file(&root.join("nested").join("b.log"), 250);
        fs::create_dir_all(root.join("empty")).expect("create empty dir");

        let scan = scan_directory(&root);
        assert!(!scan.missing);
        assert_eq!(scan.files, 2);
        assert_eq!(scan.dirs, 2, "nested and empty folders are counted");
        assert_eq!(scan.bytes, 350);
        assert_eq!(scan.skipped, 0);
        assert!(scan.errors.is_empty());

        // Scanning must not modify anything.
        assert!(root.join("a.tmp").is_file());

        let cleaned = clean_directory_contents(&root);
        assert_eq!(cleaned.files_deleted, 2);
        assert_eq!(cleaned.dirs_deleted, 2);
        assert_eq!(cleaned.bytes_freed, 350);
        assert_eq!(cleaned.skipped, 0);
        assert!(cleaned.errors.is_empty(), "errors: {:?}", cleaned.errors);
        assert!(root.is_dir(), "root folder itself must remain");
        assert_eq!(fs::read_dir(&root).expect("read root").count(), 0);

        let second_scan = scan_directory(&root);
        assert_eq!(second_scan.bytes, 0);
        assert_eq!(second_scan.files, 0);
        assert_eq!(second_scan.dirs, 0);

        fs::remove_dir_all(&root).expect("remove test dir");
    }

    #[test]
    fn missing_directory_scans_as_missing_without_errors() {
        let root = temp_test_dir("missing").join("does-not-exist");
        let scan = scan_directory(&root);
        assert!(scan.missing);
        assert!(scan.is_empty());
        assert_eq!(scan.skipped, 0);
        assert!(scan.errors.is_empty());

        let cleaned = clean_directory_contents(&root);
        assert_eq!(cleaned.files_deleted, 0);
        assert_eq!(cleaned.skipped, 1);
        assert!(!cleaned.errors.is_empty());

        fs::remove_dir_all(root.parent().expect("parent")).expect("remove test dir");
    }

    #[test]
    fn refuses_missing_root_when_cleaning() {
        let root = temp_test_dir("refuse").join("not-there");
        let cleaned = clean_directory_contents(&root);
        assert_eq!(cleaned.bytes_freed, 0);
        assert_eq!(cleaned.skipped, 1);
        assert!(cleaned.errors[0].contains("Could not open"));
        fs::remove_dir_all(root.parent().expect("parent")).expect("remove test dir");
    }

    #[test]
    fn refuses_a_plain_file_as_cleanup_root() {
        let root = temp_test_dir("file-root");
        let file = root.join("not-a-folder.txt");
        write_file(&file, 10);
        let cleaned = clean_directory_contents(&file);
        assert_eq!(cleaned.bytes_freed, 0);
        assert!(cleaned.errors[0].contains("Not a folder"));
        assert!(file.is_file(), "the file must not be deleted");
        fs::remove_dir_all(&root).expect("remove test dir");
    }

    #[test]
    fn readonly_files_are_removed() {
        let root = temp_test_dir("readonly");
        let _allow = allow_test_root(&root);
        let file = root.join("readonly.tmp");
        write_file(&file, 64);
        let mut perms = fs::metadata(&file).expect("metadata").permissions();
        perms.set_readonly(true);
        fs::set_permissions(&file, perms).expect("set readonly");

        let cleaned = clean_directory_contents(&root);
        assert_eq!(cleaned.files_deleted, 1, "errors: {:?}", cleaned.errors);
        assert_eq!(cleaned.bytes_freed, 64);
        assert!(!file.exists());
        fs::remove_dir_all(&root).expect("remove test dir");
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_are_not_followed_when_scanning_or_cleaning() {
        use std::os::unix::fs::symlink;

        let outside = temp_test_dir("outside");
        write_file(&outside.join("precious.dat"), 500);
        let root = temp_test_dir("links");
        write_file(&root.join("real.tmp"), 10);
        symlink(&outside, root.join("link-to-outside")).expect("create symlink");
        symlink(
            outside.join("precious.dat"),
            root.join("file-link.tmp"),
        )
        .expect("create file symlink");

        let scan = scan_directory(&root);
        assert_eq!(scan.bytes, 10, "linked target contents must not be counted");
        assert_eq!(scan.files, 1);

        let cleaned = clean_directory_contents(&root);
        assert_eq!(cleaned.bytes_freed, 10);
        assert_eq!(cleaned.files_deleted, 3, "real file plus both links");
        assert!(
            outside.join("precious.dat").is_file(),
            "link target must be untouched"
        );
        assert_eq!(fs::metadata(outside.join("precious.dat")).expect("target").len(), 500);
        assert!(!root.join("link-to-outside").exists());
        assert!(!root.join("file-link.tmp").exists());

        fs::remove_dir_all(&root).expect("remove test dir");
        fs::remove_dir_all(&outside).expect("remove outside dir");
    }

    #[test]
    fn nested_roots_inside_protected_folders_are_rejected_unless_allowlisted() {
        let base = temp_test_dir("nested-guard");
        let protected = base.join("Windows");
        let documents = base.join("Users").join("Demo").join("Documents");
        let system32_config = protected.join("System32").join("config");
        let allowed = base.join("Users").join("Demo").join("AppData").join("Local").join("Temp");
        let sibling = base.join("Windows-old");
        for dir in [&system32_config, &documents, &allowed, &sibling] {
            fs::create_dir_all(dir).expect("create guard test dir");
        }
        let canonical = |path: &Path| fs::canonicalize(path).expect("canonicalize");
        let protected_roots = vec![
            canonical(&protected),
            canonical(&documents).parent().expect("profile").to_path_buf(),
            canonical(&base.join("Users")),
        ];
        let allowed_roots = vec![canonical(&allowed)];

        let config = canonical(&system32_config);
        assert_eq!(
            nested_protected_violation(&config, &protected_roots, &allowed_roots),
            Some(canonical(&protected).as_path()),
            "a subfolder of a protected folder must be refused"
        );
        let docs = canonical(&documents);
        assert!(
            nested_protected_violation(&docs, &protected_roots, &allowed_roots).is_some(),
            "a Documents folder must be refused"
        );
        let protected_itself = canonical(&protected);
        assert!(
            nested_protected_violation(&protected_itself, &protected_roots, &allowed_roots)
                .is_some()
        );
        let allowed_root = canonical(&allowed);
        assert_eq!(
            nested_protected_violation(&allowed_root, &protected_roots, &allowed_roots),
            None,
            "the built-in cleanup root itself is allowed inside a protected tree"
        );
        let sibling_root = canonical(&sibling);
        assert_eq!(
            nested_protected_violation(&sibling_root, &protected_roots, &allowed_roots),
            None,
            "a name prefix is not the same as being nested"
        );

        fs::remove_dir_all(&base).expect("remove guard test dir");
    }

    #[test]
    fn category_metadata_is_consistent() {
        assert_eq!(CleanCategory::ALL.len(), 5);
        assert!(!CleanCategory::UserTemp.requires_admin());
        assert!(CleanCategory::WindowsTemp.requires_admin());
        assert!(CleanCategory::WindowsUpdateCache.requires_admin());
        assert!(CleanCategory::Prefetch.requires_admin());
        assert!(!CleanCategory::ShaderCache.requires_admin());
        for category in CleanCategory::ALL {
            assert!(!category.id().is_empty());
            assert!(!category.name().is_empty());
            assert!(!category.description().is_empty());
            assert!(!category.note().is_empty());
        }
    }
}
