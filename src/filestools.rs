//! Duplicate-file and large-file scanning for the Files page.
//!
//! Scanning never changes files. Deletion is separate, checks that every path
//! is inside one of the scanned locations, and never follows links.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

const MAX_DEPTH: usize = 64;
const MAX_FILES: usize = 300_000;
const MAX_USAGE_NODES: usize = 300_000;
const MAX_ERRORS: usize = 8;

/// Files smaller than this are not compared for duplicates.
pub const MIN_DUPLICATE_BYTES: u64 = 1024;

/// Top-level user folders offered as scan locations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScanFolder {
    Desktop,
    Documents,
    Downloads,
    Pictures,
    Music,
    Videos,
}

impl ScanFolder {
    pub const ALL: [ScanFolder; 6] = [
        ScanFolder::Desktop,
        ScanFolder::Documents,
        ScanFolder::Downloads,
        ScanFolder::Pictures,
        ScanFolder::Music,
        ScanFolder::Videos,
    ];

    pub fn id(self) -> &'static str {
        match self {
            ScanFolder::Desktop => "desktop",
            ScanFolder::Documents => "documents",
            ScanFolder::Downloads => "downloads",
            ScanFolder::Pictures => "pictures",
            ScanFolder::Music => "music",
            ScanFolder::Videos => "videos",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            ScanFolder::Desktop => "Desktop",
            ScanFolder::Documents => "Documents",
            ScanFolder::Downloads => "Downloads",
            ScanFolder::Pictures => "Pictures",
            ScanFolder::Music => "Music",
            ScanFolder::Videos => "Videos",
        }
    }

    /// Resolve the folder with Windows known-folder APIs.
    pub fn root(self) -> Option<PathBuf> {
        #[cfg(windows)]
        {
            use windows::Win32::UI::Shell::{
                FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Music,
                FOLDERID_Pictures, FOLDERID_Videos,
            };
            let folder = match self {
                ScanFolder::Desktop => &FOLDERID_Desktop,
                ScanFolder::Documents => &FOLDERID_Documents,
                ScanFolder::Downloads => &FOLDERID_Downloads,
                ScanFolder::Pictures => &FOLDERID_Pictures,
                ScanFolder::Music => &FOLDERID_Music,
                ScanFolder::Videos => &FOLDERID_Videos,
            };
            crate::winutil::known_folder(folder)
        }
        #[cfg(not(windows))]
        {
            let base = PathBuf::from(std::env::var_os("USERPROFILE")?);
            Some(match self {
                ScanFolder::Desktop => base.join("Desktop"),
                ScanFolder::Documents => base.join("Documents"),
                ScanFolder::Downloads => base.join("Downloads"),
                ScanFolder::Pictures => base.join("Pictures"),
                ScanFolder::Music => base.join("Music"),
                ScanFolder::Videos => base.join("Videos"),
            })
        }
    }
}

/// Local fixed drives (for example `C:\`) offered as scan locations.
pub fn fixed_drive_roots() -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        use windows::core::PCWSTR;
        use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDriveStringsW};
        // GetDriveTypeW returns DRIVE_FIXED (3) for local fixed disks.
        const DRIVE_FIXED: u32 = 3;
        let mut buffer = [0u16; 512];
        // SAFETY: `buffer` is a valid writable slice for the call; the API
        // writes null-terminated UTF-16 drive roots into it and returns the count.
        let length = unsafe { GetLogicalDriveStringsW(Some(&mut buffer)) } as usize;
        let length = length.min(buffer.len());
        let mut roots = Vec::new();
        for chunk in buffer[..length]
            .split(|unit| *unit == 0)
            .filter(|chunk| !chunk.is_empty())
        {
            let root = String::from_utf16_lossy(chunk);
            let mut wide: Vec<u16> = root.encode_utf16().collect();
            wide.push(0);
            // SAFETY: `wide` is a null-terminated UTF-16 string for the call.
            let kind = unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) };
            if kind == DRIVE_FIXED {
                roots.push(PathBuf::from(root));
            }
        }
        roots.sort();
        roots.dedup();
        roots
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

fn format_drive_label(root: &Path, volume_name: &str) -> String {
    let text = root.to_string_lossy();
    let trimmed = text.trim_end_matches(['\\', '/']);
    if trimmed.len() == 2 && trimmed.ends_with(':') {
        let name = volume_name.trim();
        if name.is_empty() {
            format!("Drive {trimmed}")
        } else {
            format!("Drive {trimmed} {name}")
        }
    } else {
        text.into_owned()
    }
}

#[cfg(windows)]
fn volume_display_name(root: &Path) -> Option<String> {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetVolumeInformationW};
    let text = root.to_string_lossy();
    let trimmed = text.trim_end_matches(['\\', '/']);
    if trimmed.len() != 2 || !trimmed.ends_with(':') {
        return None;
    }
    let mut wide: Vec<u16> = format!("{trimmed}\\").encode_utf16().collect();
    wide.push(0);
    let mut name = [0u16; 261];
    // SAFETY: `wide` is a null-terminated UTF-16 drive root and `name` is a
    // valid writable buffer that outlives the call.
    let result = unsafe {
        GetVolumeInformationW(
            PCWSTR(wide.as_ptr()),
            Some(&mut name),
            None,
            None,
            None,
            None,
        )
    };
    if result.is_ok() {
        let length = name.iter().position(|unit| *unit == 0).unwrap_or(name.len());
        let label = String::from_utf16_lossy(&name[..length]).trim().to_string();
        if !label.is_empty() {
            return Some(label);
        }
    }
    const DRIVE_FIXED: u32 = 3;
    const DRIVE_REMOVABLE: u32 = 2;
    // SAFETY: `wide` is a null-terminated UTF-16 drive root for the call.
    let kind = unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) };
    match kind {
        DRIVE_FIXED => Some("Local Disk".to_string()),
        DRIVE_REMOVABLE => Some("Removable Disk".to_string()),
        _ => None,
    }
}

#[cfg(not(windows))]
fn volume_display_name(_root: &Path) -> Option<String> {
    None
}

/// Short label for a scan drive in the drive dropdown, for example `Drive C: Local Disk`.
pub fn drive_label(root: &Path) -> String {
    let volume = volume_display_name(root);
    format_drive_label(root, volume.as_deref().unwrap_or(""))
}

/// Drop duplicate scan roots and any root that is inside another selected root.
pub fn normalize_roots(roots: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for root in roots {
        if out.iter().any(|kept| root.starts_with(kept)) {
            continue;
        }
        out.retain(|kept| !kept.starts_with(&root));
        out.push(root);
    }
    out
}

#[derive(Clone, Debug)]
pub struct FileEntry {
    pub path: PathBuf,
    pub size: u64,
    pub modified: Option<SystemTime>,
}

#[derive(Clone, Debug)]
pub struct DuplicateGroup {
    pub size: u64,
    pub hash: String,
    pub files: Vec<FileEntry>,
}

impl DuplicateGroup {
    /// Space that can be freed by keeping one copy.
    pub fn wasted_bytes(&self) -> u64 {
        self.size
            .saturating_mul(self.files.len().saturating_sub(1) as u64)
    }
}

#[derive(Clone, Debug, Default)]
pub struct DuplicateScan {
    pub groups: Vec<DuplicateGroup>,
    pub files_scanned: u64,
    pub wasted_bytes: u64,
    pub cancelled: bool,
}

#[derive(Clone, Debug, Default)]
pub struct LargeScan {
    pub files: Vec<FileEntry>,
    pub total_found: u64,
    pub total_bytes: u64,
    pub truncated: bool,
    pub cancelled: bool,
}

/// One direct file in a folder in the usage tree.
#[derive(Clone, Debug)]
pub struct UsageFile {
    pub name: String,
    pub size: u64,
    /// True when this file was deleted or renamed away after the scan.
    pub deleted: bool,
}

/// One folder in the disk-usage tree. `size` and `files` include all
/// subfolders. The `removed`, `deleted`, and `deleted_files` flags record
/// changes seen on disk after the scan finished; they never change the
/// scanned totals.
#[derive(Clone, Debug)]
pub struct UsageNode {
    pub path: PathBuf,
    pub name: String,
    pub size: u64,
    pub files: u64,
    pub children: Vec<UsageNode>,
    /// Direct files in this folder, sorted largest first, then lowercased
    /// name, then name.
    pub file_entries: Vec<UsageFile>,
    /// True when this folder itself was deleted or renamed away after the scan.
    pub removed: bool,
    /// True when this folder, or something inside it, was deleted after the scan.
    pub deleted: bool,
    /// Number of deleted direct child files (not inside a known child folder).
    pub deleted_files: u64,
}

#[derive(Clone, Debug, Default)]
pub struct UsageScan {
    pub roots: Vec<UsageNode>,
    pub total_bytes: u64,
    pub total_files: u64,
    pub skipped: u64,
    pub cancelled: bool,
    /// True when at least one whole drive was read from the NTFS Master File
    /// Table instead of walking folders one by one.
    pub mft: bool,
}

/// Result of one combined folder-usage and largest-files scan.
#[derive(Clone, Debug, Default)]
pub struct LargeAndUsage {
    pub large: LargeScan,
    pub usage: UsageScan,
    /// Plain-English reason when a whole drive could not be read from the MFT.
    pub mft_error: Option<String>,
}

/// Result of one folder-map scan: the folder tree plus any MFT fallback reason.
#[derive(Clone, Debug, Default)]
pub struct FolderMapScan {
    pub usage: UsageScan,
    pub mft_error: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct DeleteOutcome {
    pub deleted: u64,
    pub freed_bytes: u64,
    pub skipped: u64,
    pub errors: Vec<String>,
}

fn collect_files(
    roots: &[PathBuf],
    cancel: &AtomicBool,
    skipped: &mut u64,
) -> (Vec<FileEntry>, bool) {
    let mut files = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut cancelled = false;
    for root in roots {
        let Ok(meta) = fs::symlink_metadata(root) else {
            continue;
        };
        if crate::cleaner::is_link_like(&meta) || !meta.is_dir() {
            continue;
        }
        let mut stack = vec![(root.clone(), 0usize)];
        while let Some((dir, depth)) = stack.pop() {
            if cancel.load(Ordering::Relaxed) {
                cancelled = true;
                break;
            }
            if depth > MAX_DEPTH || files.len() >= MAX_FILES {
                *skipped = skipped.saturating_add(1);
                continue;
            }
            let entries = match fs::read_dir(&dir) {
                Ok(entries) => entries,
                Err(_) => {
                    *skipped = skipped.saturating_add(1);
                    continue;
                }
            };
            for entry in entries {
                if cancel.load(Ordering::Relaxed) {
                    cancelled = true;
                    break;
                }
                if files.len() >= MAX_FILES {
                    break;
                }
                let Ok(entry) = entry else {
                    *skipped = skipped.saturating_add(1);
                    continue;
                };
                let path = entry.path();
                let Ok(meta) = fs::symlink_metadata(&path) else {
                    *skipped = skipped.saturating_add(1);
                    continue;
                };
                if crate::cleaner::is_link_like(&meta) {
                    continue;
                }
                if meta.is_dir() {
                    stack.push((path, depth + 1));
                } else if meta.is_file() {
                    let key = path.to_string_lossy().to_lowercase();
                    if seen.insert(key) {
                        files.push(FileEntry {
                            path,
                            size: meta.len(),
                            modified: meta.modified().ok(),
                        });
                    }
                }
            }
        }
        if cancelled {
            break;
        }
    }
    (files, cancelled)
}

fn push_error(errors: &mut Vec<String>, message: String) {
    if errors.len() < MAX_ERRORS {
        errors.push(message);
    }
}

/// Find files with the same size and SHA-256 hash across the given folders.
pub fn find_duplicates(roots: &[PathBuf], cancel: &AtomicBool) -> DuplicateScan {
    let mut skipped = 0u64;
    let (files, mut cancelled) = collect_files(roots, cancel, &mut skipped);
    let mut by_size: HashMap<u64, Vec<FileEntry>> = HashMap::new();
    for file in files {
        if file.size >= MIN_DUPLICATE_BYTES {
            by_size.entry(file.size).or_default().push(file);
        }
    }

    let mut groups = Vec::new();
    let mut files_scanned = 0u64;
    for (size, entries) in by_size {
        if cancel.load(Ordering::Relaxed) {
            cancelled = true;
            break;
        }
        if entries.len() < 2 {
            continue;
        }
        let mut by_hash: HashMap<String, Vec<FileEntry>> = HashMap::new();
        for entry in entries {
            if cancel.load(Ordering::Relaxed) {
                cancelled = true;
                break;
            }
            files_scanned = files_scanned.saturating_add(1);
            if let Ok(hash) = crate::processes::sha256_file(&entry.path) {
                by_hash.entry(hash).or_default().push(entry);
            }
        }
        for (hash, mut entries) in by_hash {
            if entries.len() >= 2 {
                entries.sort_by(|a, b| a.path.cmp(&b.path));
                groups.push(DuplicateGroup { size, hash, files: entries });
            }
        }
        if cancelled {
            break;
        }
    }

    groups.sort_by(|a, b| {
        b.wasted_bytes().cmp(&a.wasted_bytes()).then_with(|| {
            let left = a.files.first().map(|file| &file.path);
            let right = b.files.first().map(|file| &file.path);
            left.cmp(&right)
        })
    });
    let wasted_bytes = groups.iter().map(DuplicateGroup::wasted_bytes).sum();
    DuplicateScan {
        groups,
        files_scanned,
        wasted_bytes,
        cancelled,
    }
}

#[allow(clippy::too_many_arguments)]
fn walk_usage(
    dir: &Path,
    name: String,
    depth: usize,
    cancel: &AtomicBool,
    skipped: &mut u64,
    cancelled: &mut bool,
    node_count: &mut usize,
    files: &mut Vec<FileEntry>,
    collect_files: bool,
) -> UsageNode {
    let mut node = UsageNode {
        path: dir.to_path_buf(),
        name,
        size: 0,
        files: 0,
        children: Vec::new(),
        file_entries: Vec::new(),
        removed: false,
        deleted: false,
        deleted_files: 0,
    };
    if *cancelled {
        return node;
    }
    if cancel.load(Ordering::Relaxed) {
        *cancelled = true;
        return node;
    }
    if depth > MAX_DEPTH || *node_count >= MAX_USAGE_NODES {
        *skipped = skipped.saturating_add(1);
        return node;
    }
    *node_count += 1;
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(_) => {
            *skipped = skipped.saturating_add(1);
            return node;
        }
    };
    for entry in entries {
        if cancel.load(Ordering::Relaxed) {
            *cancelled = true;
            break;
        }
        let Ok(entry) = entry else {
            *skipped = skipped.saturating_add(1);
            continue;
        };
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            *skipped = skipped.saturating_add(1);
            continue;
        };
        if crate::cleaner::is_link_like(&meta) {
            continue;
        }
        if meta.is_dir() {
            if *node_count >= MAX_USAGE_NODES {
                *skipped = skipped.saturating_add(1);
                continue;
            }
            let child_name = entry.file_name().to_string_lossy().into_owned();
            let child = walk_usage(
                &path,
                child_name,
                depth + 1,
                cancel,
                skipped,
                cancelled,
                node_count,
                files,
                collect_files,
            );
            node.size = node.size.saturating_add(child.size);
            node.files = node.files.saturating_add(child.files);
            node.children.push(child);
        } else if meta.is_file() {
            let file_size = meta.len();
            node.size = node.size.saturating_add(file_size);
            node.files = node.files.saturating_add(1);
            node.file_entries.push(UsageFile {
                name: entry.file_name().to_string_lossy().into_owned(),
                size: file_size,
                deleted: false,
            });
            if collect_files && files.len() < MAX_FILES {
                files.push(FileEntry {
                    path: path.clone(),
                    size: file_size,
                    modified: meta.modified().ok(),
                });
            }
        }
    }
    node.children.sort_by(|a, b| {
        b.size
            .cmp(&a.size)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    node.file_entries.sort_by(|a, b| {
        b.size
            .cmp(&a.size)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    node
}

/// Measure every folder under `roots` and collect its files for the largest-files
/// list. Sizes include all files, not only large ones. Never follows links.
fn scan_usage_inner(
    roots: &[PathBuf],
    cancel: &AtomicBool,
    files: &mut Vec<FileEntry>,
    collect_files: bool,
) -> UsageScan {
    let mut nodes = Vec::new();
    let mut skipped = 0u64;
    let mut cancelled = false;
    let mut node_count = 0usize;
    for root in roots {
        let Ok(meta) = fs::symlink_metadata(root) else {
            skipped = skipped.saturating_add(1);
            continue;
        };
        if crate::cleaner::is_link_like(&meta) || !meta.is_dir() {
            skipped = skipped.saturating_add(1);
            continue;
        }
        let name = root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| root.to_string_lossy().into_owned());
        nodes.push(walk_usage(
            root,
            name,
            0,
            cancel,
            &mut skipped,
            &mut cancelled,
            &mut node_count,
            files,
            collect_files,
        ));
        if cancelled {
            break;
        }
    }
    let total_bytes = nodes.iter().map(|node| node.size).sum();
    let total_files = nodes.iter().map(|node| node.files).sum();
    UsageScan {
        roots: nodes,
        total_bytes,
        total_files,
        skipped,
        cancelled,
        mft: false,
    }
}

/// One scan pass over `roots`: try the MFT for whole drives, fall back to a
/// folder walk, and return the usage tree, candidate file entries when
/// `collect_files` is true, and any MFT fallback reason.
fn scan_usage_roots(
    roots: &[PathBuf],
    max_files: usize,
    collect_files: bool,
    cancel: &AtomicBool,
) -> (UsageScan, Vec<FileEntry>, Option<String>) {
    let mut usage = UsageScan::default();
    let mut candidates: Vec<FileEntry> = Vec::new();
    let mut mft_error: Option<String> = None;
    for root in roots {
        if cancel.load(Ordering::Relaxed) {
            usage.cancelled = true;
            break;
        }
        let mut used_mft = false;
        if is_filesystem_root(root) {
            match crate::mft::scan_drive(root, max_files, cancel) {
                Ok(mft) => {
                    used_mft = true;
                    usage.mft = true;
                    usage.total_bytes = usage.total_bytes.saturating_add(mft.usage.total_bytes);
                    usage.total_files = usage.total_files.saturating_add(mft.usage.total_files);
                    usage.skipped = usage.skipped.saturating_add(mft.usage.skipped);
                    usage.cancelled |= mft.usage.cancelled;
                    usage.roots.extend(mft.usage.roots);
                    if collect_files {
                        candidates.extend(mft.top_files);
                    }
                }
                Err(reason) => {
                    if mft_error.is_none() {
                        mft_error = Some(reason);
                    }
                }
            }
        }
        if !used_mft {
            let mut files = Vec::new();
            let walked =
                scan_usage_inner(std::slice::from_ref(root), cancel, &mut files, collect_files);
            usage.total_bytes = usage.total_bytes.saturating_add(walked.total_bytes);
            usage.total_files = usage.total_files.saturating_add(walked.total_files);
            usage.skipped = usage.skipped.saturating_add(walked.skipped);
            usage.cancelled |= walked.cancelled;
            usage.roots.extend(walked.roots);
            if collect_files {
                candidates.extend(files);
            }
        }
        if usage.cancelled {
            break;
        }
    }
    (usage, candidates, mft_error)
}

/// Scan folders once for both the folder map and the largest-files list.
/// Every file counts, whatever its size; the list holds up to `max_results`
/// largest files. On Windows, a whole NTFS drive is read from the Master File
/// Table (MFT) when Ferrite is elevated, with a normal folder walk as fallback.
pub fn scan_large_and_usage(
    roots: &[PathBuf],
    max_results: usize,
    cancel: &AtomicBool,
) -> LargeAndUsage {
    let (usage, mut candidates, mft_error) = scan_usage_roots(roots, max_results, true, cancel);
    candidates.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.path.cmp(&b.path)));
    let total_found = usage.total_files;
    let total_bytes = usage.total_bytes;
    let truncated = candidates.len() > max_results;
    candidates.truncate(max_results);
    LargeAndUsage {
        large: LargeScan {
            files: candidates,
            total_found,
            total_bytes,
            truncated,
            cancelled: usage.cancelled,
        },
        usage,
        mft_error,
    }
}

/// Scan folders once for the folder map only. Every file counts. On Windows,
/// a whole NTFS drive is read from the Master File Table (MFT) when Ferrite is
/// elevated, with a normal folder walk as fallback. No largest-files list is
/// built. The map keeps only direct file names and sizes for map chunks, not
/// full file paths.
pub fn scan_folder_map(roots: &[PathBuf], cancel: &AtomicBool) -> FolderMapScan {
    let (usage, _, mft_error) = scan_usage_roots(roots, 0, false, cancel);
    FolderMapScan { usage, mft_error }
}

/// Mark a path that was deleted (or renamed away) after the scan. The deepest
/// folder node that contains the path, the matching file chunk and ancestors
/// are marked, so the deleted map block can turn red. Returns true when the
/// path belongs to a scanned root.
pub fn usage_mark_deleted(usage: &mut UsageScan, path: &Path) -> bool {
    fn mark(nodes: &mut [UsageNode], path: &Path) -> bool {
        for node in nodes {
            if path == node.path {
                node.removed = true;
                node.deleted = true;
                return true;
            }
            if !path.starts_with(&node.path) {
                continue;
            }
            if mark(&mut node.children, path) {
                node.deleted = true;
                return true;
            }
            if path.parent() == Some(node.path.as_path()) {
                if let Some(file_name) = path.file_name() {
                    let file_name = file_name.to_string_lossy();
                    if let Some(index) = node
                        .file_entries
                        .iter()
                        .position(|file| file.name.eq_ignore_ascii_case(file_name.as_ref()))
                    {
                        if !node.file_entries[index].deleted {
                            node.file_entries[index].deleted = true;
                            node.deleted_files = node.deleted_files.saturating_add(1);
                        }
                        node.deleted = true;
                        return true;
                    }
                }
            }
            node.deleted_files = node.deleted_files.saturating_add(1);
            node.deleted = true;
            return true;
        }
        false
    }
    mark(&mut usage.roots, path)
}

/// One block of the treemap, in pixels relative to the host window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TreemapRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

fn worst_aspect(row: &[f64], row_area: f64, short_side: f64) -> f64 {
    if row.is_empty() || row_area <= 0.0 || short_side <= 0.0 {
        return f64::INFINITY;
    }
    let mut max = 0.0f64;
    let mut min = f64::INFINITY;
    for area in row {
        max = max.max(*area);
        min = min.min(*area);
    }
    if min <= 0.0 {
        return f64::INFINITY;
    }
    let side_sq = short_side * short_side;
    (side_sq * max / (row_area * row_area)).max(row_area * row_area / (side_sq * min))
}

/// Lay out blocks in input order inside the given rectangle. Block areas are
/// proportional to `weights`. Non-positive or invalid weights get empty rects.
pub fn squarify_rects(weights: &[f64], x: f32, y: f32, width: f32, height: f32) -> Vec<TreemapRect> {
    let empty = TreemapRect {
        x,
        y,
        w: 0.0,
        h: 0.0,
    };
    let total: f64 = weights
        .iter()
        .filter(|weight| weight.is_finite() && **weight > 0.0)
        .sum();
    if weights.is_empty() || total <= 0.0 || width <= 0.0 || height <= 0.0 {
        return vec![empty; weights.len()];
    }
    let areas: Vec<f64> = weights
        .iter()
        .map(|weight| {
            if weight.is_finite() && *weight > 0.0 {
                weight / total * (width as f64 * height as f64)
            } else {
                0.0
            }
        })
        .collect();
    let mut rects = Vec::with_capacity(weights.len());
    let mut rx = x;
    let mut ry = y;
    let mut rw = width;
    let mut rh = height;
    let mut start = 0usize;
    while start < areas.len() {
        if areas[start] <= 0.0 || rw <= 0.0 || rh <= 0.0 {
            rects.push(TreemapRect {
                x: rx,
                y: ry,
                w: 0.0,
                h: 0.0,
            });
            start += 1;
            continue;
        }
        let short = rw.min(rh) as f64;
        let mut end = start + 1;
        let mut row_area = areas[start];
        let mut best = worst_aspect(&areas[start..end], row_area, short);
        while end < areas.len() && areas[end] > 0.0 {
            let candidate_area = row_area + areas[end];
            let candidate = worst_aspect(&areas[start..=end], candidate_area, short);
            if candidate <= best {
                row_area = candidate_area;
                end += 1;
                best = candidate;
            } else {
                break;
            }
        }
        if rw >= rh {
            let col_w = (row_area / rh as f64) as f32;
            let mut cy = ry;
            for area in &areas[start..end] {
                let h = (*area / row_area * rh as f64) as f32;
                rects.push(TreemapRect {
                    x: rx,
                    y: cy,
                    w: col_w,
                    h,
                });
                cy += h;
            }
            rx += col_w;
            rw = (rw - col_w).max(0.0);
        } else {
            let row_h = (row_area / rw as f64) as f32;
            let mut cx = rx;
            for area in &areas[start..end] {
                let w = (*area / row_area * rw as f64) as f32;
                rects.push(TreemapRect {
                    x: cx,
                    y: ry,
                    w,
                    h: row_h,
                });
                cx += w;
            }
            ry += row_h;
            rh = (rh - row_h).max(0.0);
        }
        start = end;
    }
    rects
}

/// Kind of one chunk in the nested folder map.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TreemapChunkKind {
    Folder,
    File,
    Other,
    DeletedItems,
}

/// One chunk of the nested folder map, in pixels relative to the host window.
#[derive(Clone, Copy, Debug)]
pub struct TreemapChunk<'a> {
    pub rect: TreemapRect,
    /// 0 = direct content of the selected/zoomed folder; 1+ = nested chunks.
    pub depth: usize,
    /// Color seed shared by a top-level block and all nested chunks inside it.
    pub top_index: usize,
    pub kind: TreemapChunkKind,
    /// Folder chunk: the folder it represents. File/Other/DeletedItems chunk:
    /// the folder that contains it.
    pub folder: &'a UsageNode,
    /// None for direct content of the selected folder; Some(immediate parent
    /// folder) for nested chunks.
    pub parent: Option<&'a UsageNode>,
    /// Index into `folder.file_entries` for File chunks.
    pub file_index: Option<usize>,
    pub size: u64,
    /// Resolved header height for a folder chunk that was actually split into
    /// nested chunks: 32px for large split top-level folders, 17px for large
    /// split nested folders, 0 when the folder has no header.
    pub header_height: f32,
    /// True when nested chunks were actually drawn inside this folder chunk.
    pub has_children: bool,
    /// True only for a Folder chunk whose folder itself was deleted (whole block red).
    pub removed: bool,
    /// True for a deleted file leaf, a removed folder, a deleted-items marker,
    /// or an aggregated remainder that contains deleted items.
    pub deleted: bool,
    /// True when this chunk or anything below it has deleted items (for
    /// hover/help; does not paint a folder red).
    pub deleted_inside: bool,
    /// True when this folder has a deleted item in a branch that could not be
    /// drawn as its own chunk at this zoom (too deep, too small, or over the
    /// chunk limit). The UI keeps the folder fill normal and draws a small red
    /// marker instead.
    pub unshown_deleted: bool,
    /// Count for Other (omitted items) and DeletedItems (unmatched deleted
    /// direct files); 1 for File.
    pub item_count: u64,
}

const TREEMAP_MAX_ITEMS: usize = 4096;
const TREEMAP_MAX_CHUNKS: usize = 6000;
const TREEMAP_MAX_DEPTH: usize = 4;
const TREEMAP_MAX_DELETED_DEPTH: usize = 8;
const TREEMAP_MIN_SUBDIVIDE_SIDE: f32 = 18.0;
const TREEMAP_MIN_SUBDIVIDE_AREA: f32 = 1400.0;
/// Nested folders can split into smaller child boxes than top-level folders so
/// boxes and compact names still show on medium folders like `Masterchef`.
const TREEMAP_NESTED_MIN_SUBDIVIDE_AREA: f32 = 700.0;

fn treemap_min_subdivide_area(depth: usize) -> f32 {
    if depth == 0 {
        TREEMAP_MIN_SUBDIVIDE_AREA
    } else {
        TREEMAP_NESTED_MIN_SUBDIVIDE_AREA
    }
}
const TREEMAP_MIN_DELETED_SIDE: f32 = 8.0;
const TREEMAP_MIN_DELETED_AREA: f32 = 256.0;
/// Shared label metrics for top-level map chunks. Layout and drawing use the
/// same values so label text never overlaps nested chunks.
pub const TREEMAP_LABEL_TOP: f32 = 3.0;
pub const TREEMAP_DETAIL_TOP: f32 = 18.0;
pub const TREEMAP_LABEL_MIN_WIDTH: f32 = 44.0;
pub const TREEMAP_LABEL_MIN_HEIGHT: f32 = 16.0;
pub const TREEMAP_DETAIL_MIN_HEIGHT: f32 = 34.0;

/// Split folder blocks with enough room get a header strip and a frame, so
/// nested chunks visibly sit inside the folder block. Top-level folders use a
/// taller two-line header; nested folders use a compact name bar. Smaller
/// blocks skip the header but still get a frame in the UI when they split.
const TREEMAP_TOP_FOLDER_HEADER: f32 = 32.0;
pub const TREEMAP_NESTED_FOLDER_HEADER: f32 = 17.0;
pub const TREEMAP_NESTED_LABEL_TOP: f32 = 2.0;
const TREEMAP_TOP_FOLDER_INSET: f32 = 2.0;
const TREEMAP_NESTED_LABEL_MIN_WIDTH: f32 = 32.0;

pub fn treemap_folder_header(depth: usize, kind: TreemapChunkKind, rect: TreemapRect) -> f32 {
    if kind != TreemapChunkKind::Folder {
        return 0.0;
    }
    let (header, min_width) = if depth == 0 {
        (TREEMAP_TOP_FOLDER_HEADER, TREEMAP_LABEL_MIN_WIDTH)
    } else {
        (TREEMAP_NESTED_FOLDER_HEADER, TREEMAP_NESTED_LABEL_MIN_WIDTH)
    };
    let label_width = rect.w - 2.0;
    let child_w = rect.w - 2.0 * TREEMAP_TOP_FOLDER_INSET;
    let child_h = rect.h - header - TREEMAP_TOP_FOLDER_INSET;
    let label_fits = if depth == 0 {
        label_width > min_width
    } else {
        label_width >= min_width
    };
    if label_fits
        && child_w >= TREEMAP_MIN_SUBDIVIDE_SIDE
        && child_h >= TREEMAP_MIN_SUBDIVIDE_SIDE
        && child_w * child_h >= treemap_min_subdivide_area(depth)
    {
        header
    } else {
        0.0
    }
}

fn treemap_child_bounds(header: f32, rect: TreemapRect) -> TreemapRect {
    if header <= 0.0 {
        return rect;
    }
    TreemapRect {
        x: rect.x + TREEMAP_TOP_FOLDER_INSET,
        y: rect.y + header,
        w: (rect.w - 2.0 * TREEMAP_TOP_FOLDER_INSET).max(0.0),
        h: (rect.h - header - TREEMAP_TOP_FOLDER_INSET).max(0.0),
    }
}

struct TreemapSource<'a> {
    kind: TreemapChunkKind,
    folder: &'a UsageNode,
    file_index: Option<usize>,
    size: u64,
    removed: bool,
    deleted: bool,
    deleted_inside: bool,
    item_count: u64,
}

fn treemap_sources<'a>(node: &'a UsageNode) -> Vec<TreemapSource<'a>> {
    let mut sources = Vec::new();
    for child in &node.children {
        let has_deleted = child.removed || child.deleted || child.deleted_files > 0;
        if child.size == 0 && !has_deleted {
            continue;
        }
        sources.push(TreemapSource {
            kind: TreemapChunkKind::Folder,
            folder: child,
            file_index: None,
            size: child.size,
            removed: child.removed,
            deleted: child.removed,
            deleted_inside: has_deleted,
            item_count: child.files,
        });
    }
    for (index, file) in node.file_entries.iter().enumerate() {
        if file.size == 0 && !file.deleted {
            continue;
        }
        sources.push(TreemapSource {
            kind: TreemapChunkKind::File,
            folder: node,
            file_index: Some(index),
            size: file.size,
            removed: false,
            deleted: file.deleted,
            deleted_inside: file.deleted,
            item_count: 1,
        });
    }
    let matched_deleted = node
        .file_entries
        .iter()
        .filter(|file| file.deleted)
        .count() as u64;
    let unmatched = node.deleted_files.saturating_sub(matched_deleted);
    if unmatched > 0 {
        sources.push(TreemapSource {
            kind: TreemapChunkKind::DeletedItems,
            folder: node,
            file_index: None,
            size: 0,
            removed: false,
            deleted: true,
            deleted_inside: true,
            item_count: unmatched,
        });
    }
    sources.sort_by_key(|source| std::cmp::Reverse(source.size));
    if sources.len() > TREEMAP_MAX_ITEMS {
        treemap_aggregate_tail(node, &mut sources, TREEMAP_MAX_ITEMS - 1);
    }
    sources
}

/// Build one `Other` source that sums the sizes and deletion flags of every
/// omitted entry.
fn treemap_aggregate_sources<'a>(
    node: &'a UsageNode,
    omitted: &[TreemapSource<'a>],
) -> TreemapSource<'a> {
    let mut omitted_size = 0u64;
    let mut omitted_deleted = false;
    for source in omitted {
        omitted_size = omitted_size.saturating_add(source.size);
        omitted_deleted |= source.deleted || source.deleted_inside || source.removed;
    }
    TreemapSource {
        kind: TreemapChunkKind::Other,
        folder: node,
        file_index: None,
        size: omitted_size,
        removed: false,
        deleted: omitted_deleted,
        deleted_inside: omitted_deleted,
        item_count: omitted.len() as u64,
    }
}

/// Merge every source after the first `keep` into one `Other` source so a
/// trimmed level still covers its whole rectangle and keeps honest totals.
fn treemap_aggregate_tail<'a>(
    node: &'a UsageNode,
    sources: &mut Vec<TreemapSource<'a>>,
    keep: usize,
) {
    if keep >= sources.len() {
        return;
    }
    let omitted = sources.split_off(keep);
    sources.push(treemap_aggregate_sources(node, &omitted));
    sources.sort_by_key(|source| std::cmp::Reverse(source.size));
}

/// Fit one level into `slots` chunks. Folders are kept first and reserve child
/// slots before direct files do, so a tight shared budget cannot flatten every
/// folder into an `Other` block. All remaining entries merge into one `Other`
/// source that costs one slot.
fn treemap_fit_budget<'a>(
    node: &'a UsageNode,
    sources: &mut Vec<TreemapSource<'a>>,
    slots: usize,
) {
    if sources.len() <= slots {
        return;
    }
    if slots == 0 {
        sources.clear();
        return;
    }
    let own_slots = slots.saturating_sub(1);
    let mut kept = Vec::with_capacity(slots);
    let mut removed_folders = Vec::new();
    let mut deferred = Vec::new();
    let mut omitted = Vec::new();
    let mut folders_taken = 0usize;
    for source in sources.drain(..) {
        if source.kind == TreemapChunkKind::Folder {
            if source.removed {
                removed_folders.push(source);
            } else if folders_taken < own_slots {
                folders_taken += 1;
                kept.push(source);
            } else {
                omitted.push(source);
            }
        } else {
            deferred.push(source);
        }
    }
    let free = own_slots.saturating_sub(kept.len());
    // Keep one child slot for every active folder that fit, up to the free
    // space.
    let child_reserve = folders_taken.min(free);
    let mut remaining = free.saturating_sub(child_reserve);
    // Removed folders have no children to split, but keep their red block
    // ahead of plain files when room remains.
    for source in removed_folders {
        if remaining > 0 {
            remaining -= 1;
            kept.push(source);
        } else {
            omitted.push(source);
        }
    }
    // `deferred` is still in descending size order, so the largest non-folder
    // entries stay visible and the smallest join `Other`.
    for source in deferred {
        if remaining > 0 {
            remaining -= 1;
            kept.push(source);
        } else {
            omitted.push(source);
        }
    }
    if !omitted.is_empty() {
        kept.push(treemap_aggregate_sources(node, &omitted));
    }
    kept.sort_by_key(|source| std::cmp::Reverse(source.size));
    *sources = kept;
}

/// Chunk-budget weight for one sibling. Folders that hold more files can use
/// more nested chunks, capped by the per-folder item cap so one huge folder
/// cannot take the whole map budget from another big folder.
fn treemap_source_budget_weight(source: &TreemapSource<'_>) -> u64 {
    if source.kind == TreemapChunkKind::Folder {
        source
            .item_count
            .min(TREEMAP_MAX_ITEMS as u64)
            .saturating_add(4)
    } else {
        1
    }
}

fn layout_treemap_level<'a>(
    node: &'a UsageNode,
    depth: usize,
    top_index: Option<usize>,
    bounds: TreemapRect,
    limit: usize,
    out: &mut Vec<TreemapChunk<'a>>,
) {
    if !bounds.x.is_finite()
        || !bounds.y.is_finite()
        || !bounds.w.is_finite()
        || !bounds.h.is_finite()
        || bounds.w <= 0.0
        || bounds.h <= 0.0
    {
        return;
    }
    let mut sources = treemap_sources(node);
    if sources.is_empty() {
        return;
    }
    let remaining_slots = limit.saturating_sub(out.len());
    if remaining_slots == 0 {
        return;
    }
    // If this level cannot give every source its own block, fold the rest
    // into one `Other` block before layout. That keeps every source
    // represented, keeps the sizes complete, and makes the layout tile the
    // whole rectangle instead of leaving blank space at the chunk limit.
    if sources.len() > remaining_slots {
        treemap_fit_budget(node, &mut sources, remaining_slots);
    }
    let floor = (node.size / 200).max(1) as f64;
    let weights: Vec<f64> = sources
        .iter()
        .map(|source| {
            if source.size == 0 {
                floor
            } else {
                source.size as f64
            }
        })
        .collect();
    let rects = squarify_rects(&weights, bounds.x, bounds.y, bounds.w, bounds.h);
    // Share the remaining chunk budget across siblings instead of letting the
    // first depth-first branch use it all. Unused shares flow to later
    // siblings, so every folder with room keeps its header and nested blocks.
    let budget_weights: Vec<u64> = sources
        .iter()
        .map(|source| treemap_source_budget_weight(source).max(1))
        .collect();
    let mut remaining_weight: u64 = budget_weights.iter().sum();
    for (index, source) in sources.iter().enumerate() {
        if out.len() >= limit {
            break;
        }
        let current_weight = budget_weights[index];
        let remaining_weight_for_share = remaining_weight.max(1);
        remaining_weight = remaining_weight.saturating_sub(current_weight);
        let Some(rect) = rects.get(index).copied() else {
            continue;
        };
        if rect.w <= 0.0 || rect.h <= 0.0 {
            continue;
        }
        let before_slots = limit.saturating_sub(out.len());
        let top = top_index.unwrap_or(index);
        let chunk_index = out.len();
        out.push(TreemapChunk {
            rect,
            depth,
            top_index: top,
            kind: source.kind,
            folder: source.folder,
            parent: if depth == 0 { None } else { Some(node) },
            file_index: source.file_index,
            size: source.size,
            header_height: 0.0,
            has_children: false,
            removed: source.removed,
            deleted: source.deleted,
            deleted_inside: source.deleted_inside,
            unshown_deleted: false,
            item_count: source.item_count,
        });
        let after_own = out.len();
        let remaining_siblings = sources.len().saturating_sub(index + 1);
        let slots_after_own = limit.saturating_sub(after_own);
        let fair_extra = if remaining_siblings == 0 {
            slots_after_own
        } else {
            let fair_total = ((before_slots as u64).saturating_mul(current_weight)
                / remaining_weight_for_share)
                .max(1) as usize;
            // Fitting the level above guarantees every later sibling its own
            // slot. Reserve one child slot for each later folder before giving
            // extra chunks to the current sibling, so many equal folders all
            // keep a nested child block instead of rounding down to flat blocks.
            let slack = slots_after_own.saturating_sub(remaining_siblings);
            let remaining_folder_siblings = sources[index + 1..]
                .iter()
                .filter(|sibling| {
                    sibling.kind == TreemapChunkKind::Folder && !sibling.removed
                })
                .count();
            let reserved_child_slots = remaining_folder_siblings.min(slack);
            let extra_room = slack.saturating_sub(reserved_child_slots);
            let minimum_extra = usize::from(
                source.kind == TreemapChunkKind::Folder
                    && !source.removed
                    && extra_room > 0,
            );
            fair_total
                .saturating_sub(1)
                .max(minimum_extra)
                .min(extra_room)
        };
        let child_limit = after_own.saturating_add(fair_extra);
        let deletion_branch = source.kind == TreemapChunkKind::Folder
            && !source.removed
            && source.deleted_inside;
        let (min_side, min_area, depth_limit) = if deletion_branch {
            (
                TREEMAP_MIN_DELETED_SIDE,
                TREEMAP_MIN_DELETED_AREA,
                TREEMAP_MAX_DELETED_DEPTH,
            )
        } else {
            (
                TREEMAP_MIN_SUBDIVIDE_SIDE,
                treemap_min_subdivide_area(depth),
                TREEMAP_MAX_DEPTH,
            )
        };
        let header = treemap_folder_header(depth, source.kind, rect);
        let child_bounds = treemap_child_bounds(header, rect);
        let can_subdivide = source.kind == TreemapChunkKind::Folder
            && !source.removed
            && depth < depth_limit
            && child_bounds.w >= min_side
            && child_bounds.h >= min_side
            && child_bounds.w * child_bounds.h >= min_area
            && out.len() < child_limit;
        let before_children = out.len();
        if can_subdivide {
            layout_treemap_level(
                source.folder,
                depth + 1,
                Some(top),
                child_bounds,
                child_limit,
                out,
            );
        }
        // Only show a frame or header when nested chunks were actually drawn
        // inside the folder; otherwise the block stays a flat chunk.
        if out.len() > before_children {
            if let Some(chunk) = out.get_mut(chunk_index) {
                chunk.has_children = true;
                chunk.header_height = header;
            }
        }
        if deletion_branch {
            let deletion_shown = out
                .get(chunk_index + 1..)
                .is_some_and(|nested| {
                    nested
                        .iter()
                        .any(|chunk| chunk.deleted || chunk.unshown_deleted)
                });
            if !deletion_shown {
                if let Some(chunk) = out.get_mut(chunk_index) {
                    chunk.unshown_deleted = true;
                }
            }
        }
    }
}

/// Lay out the nested folder map for `selected`. A folder block is split into
/// smaller blocks for its subfolders and files, recursively, so one deleted
/// file only turns its own small chunk red. Top-level chunks have depth 0;
/// split nested folders can show a compact name in their header, and other
/// nested chunks stay unlabeled until the user zooms into a folder.
pub fn usage_treemap_chunks<'a>(
    selected: &'a UsageNode,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
) -> Vec<TreemapChunk<'a>> {
    let mut chunks = Vec::new();
    if !x.is_finite()
        || !y.is_finite()
        || !width.is_finite()
        || !height.is_finite()
        || width <= 0.0
        || height <= 0.0
    {
        return chunks;
    }
    layout_treemap_level(
        selected,
        0,
        None,
        TreemapRect {
            x,
            y,
            w: width,
            h: height,
        },
        TREEMAP_MAX_CHUNKS,
        &mut chunks,
    );
    chunks
}

/// Permanently delete files. Every file must be inside one of `roots`.
/// Links and paths outside the roots are skipped and reported.
pub fn delete_files_in_roots(paths: &[PathBuf], roots: &[PathBuf]) -> DeleteOutcome {
    let canonical_roots: Vec<PathBuf> = roots
        .iter()
        .filter_map(|root| fs::canonicalize(root).ok())
        .collect();
    let mut outcome = DeleteOutcome::default();
    for path in paths {
        let meta = match fs::symlink_metadata(path) {
            Ok(meta) => meta,
            Err(error) => {
                outcome.skipped = outcome.skipped.saturating_add(1);
                push_error(&mut outcome.errors, format!("{}: {error}", path.display()));
                continue;
            }
        };
        if !meta.is_file() || crate::cleaner::is_link_like(&meta) {
            outcome.skipped = outcome.skipped.saturating_add(1);
            continue;
        }
        let canonical = match fs::canonicalize(path) {
            Ok(path) => path,
            Err(error) => {
                outcome.skipped = outcome.skipped.saturating_add(1);
                push_error(&mut outcome.errors, format!("{}: {error}", path.display()));
                continue;
            }
        };
        if !canonical_roots.iter().any(|root| canonical.starts_with(root)) {
            outcome.skipped = outcome.skipped.saturating_add(1);
            push_error(
                &mut outcome.errors,
                format!(
                    "Refused to delete a file outside the scan locations: {}",
                    path.display()
                ),
            );
            continue;
        }
        match fs::remove_file(&canonical) {
            Ok(()) => {
                outcome.deleted = outcome.deleted.saturating_add(1);
                outcome.freed_bytes = outcome.freed_bytes.saturating_add(meta.len());
            }
            Err(error) => {
                outcome.skipped = outcome.skipped.saturating_add(1);
                push_error(&mut outcome.errors, format!("{}: {error}", path.display()));
            }
        }
    }
    outcome
}

/// True when `path` is a filesystem root such as `C:\`, `C:/`, `\\?\C:\`,
/// or `/`. A scanned filesystem root cannot be deleted as a folder.
pub fn is_filesystem_root(path: &Path) -> bool {
    let text = path.to_string_lossy();
    let trimmed = text.trim_end_matches(['\\', '/']);
    let plain = trimmed.strip_prefix("\\\\?\\").unwrap_or(trimmed);
    let bytes = plain.as_bytes();
    if bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return true;
    }
    let mut components = path.components();
    matches!(components.next(), Some(std::path::Component::RootDir)) && components.next().is_none()
}

/// True when `path` is strictly inside one of the scanned roots and does not
/// contain another scanned root. A scanned whole-drive root itself cannot be
/// deleted, but folders inside that drive can be deleted after confirmation.
fn folder_within_roots(path: &Path, roots: &[PathBuf]) -> bool {
    let inside = roots
        .iter()
        .any(|root| path.starts_with(root) && path != root);
    let contains_root = roots.iter().any(|root| root.starts_with(path));
    inside && !contains_root
}

/// True when `path` is a folder inside one of the scanned roots, is not a
/// scanned root itself, and does not contain another scanned root. Whole-drive
/// subfolders are allowed; the drive root itself is refused.
pub fn folder_can_delete(path: &Path, roots: &[PathBuf]) -> bool {
    folder_within_roots(path, roots)
}

fn delete_folder_tree(dir: &Path, depth: usize, outcome: &mut DeleteOutcome) -> bool {
    if depth > MAX_DEPTH {
        outcome.skipped = outcome.skipped.saturating_add(1);
        push_error(
            &mut outcome.errors,
            format!("Skipped a folder nested too deeply: {}", dir.display()),
        );
        return false;
    }
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) => {
            outcome.skipped = outcome.skipped.saturating_add(1);
            push_error(&mut outcome.errors, format!("{}: {error}", dir.display()));
            return false;
        }
    };
    let mut clean = true;
    for entry in entries {
        let Ok(entry) = entry else {
            outcome.skipped = outcome.skipped.saturating_add(1);
            clean = false;
            continue;
        };
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            outcome.skipped = outcome.skipped.saturating_add(1);
            clean = false;
            continue;
        };
        if crate::cleaner::is_link_like(&meta) {
            outcome.skipped = outcome.skipped.saturating_add(1);
            clean = false;
            continue;
        }
        if meta.is_dir() {
            if !delete_folder_tree(&path, depth + 1, outcome) {
                clean = false;
            }
        } else if meta.is_file() {
            match fs::remove_file(&path) {
                Ok(()) => {
                    outcome.deleted = outcome.deleted.saturating_add(1);
                    outcome.freed_bytes = outcome.freed_bytes.saturating_add(meta.len());
                }
                Err(error) => {
                    outcome.skipped = outcome.skipped.saturating_add(1);
                    clean = false;
                    push_error(&mut outcome.errors, format!("{}: {error}", path.display()));
                }
            }
        } else {
            outcome.skipped = outcome.skipped.saturating_add(1);
            clean = false;
        }
    }
    if clean {
        if let Err(error) = fs::remove_dir(dir) {
            outcome.skipped = outcome.skipped.saturating_add(1);
            push_error(&mut outcome.errors, format!("{}: {error}", dir.display()));
            return false;
        }
    }
    clean
}

/// Permanently delete a folder and its files. The folder must be strictly
/// inside `roots` and must not contain another scanned root, so a scanned
/// whole-drive root itself cannot be deleted. Links are never followed or
/// deleted, and locked or inaccessible items are skipped.
pub fn delete_folder_in_roots(path: &Path, roots: &[PathBuf]) -> DeleteOutcome {
    let canonical_roots: Vec<PathBuf> = roots
        .iter()
        .filter_map(|root| fs::canonicalize(root).ok())
        .collect();
    let mut outcome = DeleteOutcome::default();
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) => {
            outcome.skipped = outcome.skipped.saturating_add(1);
            push_error(&mut outcome.errors, format!("{}: {error}", path.display()));
            return outcome;
        }
    };
    if !meta.is_dir() || crate::cleaner::is_link_like(&meta) {
        outcome.skipped = outcome.skipped.saturating_add(1);
        push_error(
            &mut outcome.errors,
            format!(
                "Refused to delete a link or a path that is not a folder: {}",
                path.display()
            ),
        );
        return outcome;
    }
    let canonical = match fs::canonicalize(path) {
        Ok(path) => path,
        Err(error) => {
            outcome.skipped = outcome.skipped.saturating_add(1);
            push_error(&mut outcome.errors, format!("{}: {error}", path.display()));
            return outcome;
        }
    };
    if !folder_within_roots(&canonical, &canonical_roots) {
        outcome.skipped = outcome.skipped.saturating_add(1);
        push_error(
            &mut outcome.errors,
            format!(
                "Refused to delete a folder outside the scan locations or that contains a scan location: {}",
                path.display()
            ),
        );
        return outcome;
    }
    let _ = delete_folder_tree(&canonical, 0, &mut outcome);
    outcome
}

/// Remove one deleted file from the folder tree totals. Returns true when the
/// file counted toward at least one scanned root.
pub fn usage_remove_file(usage: &mut UsageScan, path: &Path, size: u64) -> bool {
    fn descend(node: &mut UsageNode, path: &Path, size: u64) {
        node.size = node.size.saturating_sub(size);
        node.files = node.files.saturating_sub(1);
        for child in node.children.iter_mut() {
            if path.starts_with(&child.path) {
                descend(child, path, size);
            }
        }
    }
    let mut roots_hit = 0u64;
    for root in usage.roots.iter_mut() {
        if path.starts_with(&root.path) {
            descend(root, path, size);
            roots_hit += 1;
        }
    }
    if roots_hit > 0 {
        usage.total_bytes = usage
            .total_bytes
            .saturating_sub(size.saturating_mul(roots_hit));
        usage.total_files = usage.total_files.saturating_sub(roots_hit);
    }
    roots_hit > 0
}

/// Remove a deleted folder and its whole subtree from the folder tree.
pub fn usage_remove_node(usage: &mut UsageScan, path: &Path) -> bool {
    fn remove(nodes: &mut Vec<UsageNode>, path: &Path) -> Option<(u64, u64)> {
        if let Some(index) = nodes.iter().position(|node| node.path == path) {
            let node = nodes.remove(index);
            return Some((node.size, node.files));
        }
        for node in nodes.iter_mut() {
            if let Some((size, files)) = remove(&mut node.children, path) {
                node.size = node.size.saturating_sub(size);
                node.files = node.files.saturating_sub(files);
                return Some((size, files));
            }
        }
        None
    }
    let mut removed = false;
    let mut total_size = 0u64;
    let mut total_files = 0u64;
    while let Some((size, files)) = remove(&mut usage.roots, path) {
        removed = true;
        total_size = total_size.saturating_add(size);
        total_files = total_files.saturating_add(files);
    }
    if removed {
        usage.total_bytes = usage.total_bytes.saturating_sub(total_size);
        usage.total_files = usage.total_files.saturating_sub(total_files);
    }
    removed
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempTree {
        root: PathBuf,
    }

    impl TempTree {
        fn new(label: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let root = std::env::temp_dir().join(format!(
                "ferrite-files-test-{}-{}-{}",
                label,
                std::process::id(),
                nanos
            ));
            fs::create_dir_all(&root).expect("create temp tree");
            Self { root }
        }

        fn write(&self, relative: &str, bytes: &[u8]) -> PathBuf {
            let path = self.root.join(relative);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).expect("create parent");
            }
            let mut file = fs::File::create(&path).expect("create file");
            file.write_all(bytes).expect("write file");
            path
        }
    }

    impl Drop for TempTree {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn usage_file(name: &str, size: u64, deleted: bool) -> UsageFile {
        UsageFile {
            name: name.to_string(),
            size,
            deleted,
        }
    }

    fn usage_node(
        path: PathBuf,
        name: &str,
        size: u64,
        files: u64,
        children: Vec<UsageNode>,
        file_entries: Vec<UsageFile>,
    ) -> UsageNode {
        UsageNode {
            path,
            name: name.to_string(),
            size,
            files,
            children,
            file_entries,
            removed: false,
            deleted: false,
            deleted_files: 0,
        }
    }

    #[test]
    fn finds_duplicate_files_with_same_content() {
        let tree = TempTree::new("dups");
        let payload = vec![b'x'; 4096];
        tree.write("a.bin", &payload);
        tree.write("nested/b.bin", &payload);
        tree.write("c.bin", b"different content");
        let cancel = AtomicBool::new(false);
        let scan = find_duplicates(&[tree.root.clone()], &cancel);
        assert_eq!(scan.groups.len(), 1);
        assert_eq!(scan.groups[0].files.len(), 2);
        assert_eq!(scan.groups[0].size, 4096);
        assert!(scan.groups[0].wasted_bytes() >= 4096);
    }

    #[test]
    fn builds_usage_tree_with_folder_sizes() {
        let tree = TempTree::new("usage");
        tree.write("a.bin", &[0u8; 100]);
        tree.write("sub/b.bin", &[0u8; 300]);
        tree.write("sub/deep/c.bin", &[0u8; 600]);
        tree.write("other/d.bin", &[0u8; 50]);
        let cancel = AtomicBool::new(false);
        let scan = scan_large_and_usage(&[tree.root.clone()], 10, &cancel);
        let usage = scan.usage;
        assert!(!usage.cancelled);
        assert_eq!(usage.total_bytes, 1050);
        assert_eq!(usage.total_files, 4);
        let root = &usage.roots[0];
        assert_eq!(root.size, 1050);
        assert_eq!(root.children.len(), 2);
        assert_eq!(root.children[0].name, "sub");
        assert_eq!(root.children[0].size, 900);
        assert_eq!(root.children[0].files, 2);
        assert_eq!(root.children[0].children[0].name, "deep");
        assert_eq!(root.children[0].children[0].size, 600);
        assert_eq!(root.children[1].name, "other");
        assert_eq!(root.children[1].size, 50);
        assert_eq!(root.file_entries.len(), 1);
        assert_eq!(root.file_entries[0].name, "a.bin");
        assert_eq!(root.file_entries[0].size, 100);
        assert!(!root.file_entries[0].deleted);
        assert_eq!(root.children[0].file_entries.len(), 1);
        assert_eq!(root.children[0].file_entries[0].name, "b.bin");
        assert_eq!(root.children[0].file_entries[0].size, 300);
        assert_eq!(root.children[0].children[0].file_entries.len(), 1);
        assert_eq!(root.children[0].children[0].file_entries[0].name, "c.bin");
        assert_eq!(root.children[0].children[0].file_entries[0].size, 600);
        assert_eq!(root.children[1].file_entries.len(), 1);
        assert_eq!(root.children[1].file_entries[0].name, "d.bin");
        assert_eq!(root.children[1].file_entries[0].size, 50);
    }

    #[test]
    fn usage_file_entries_sort_largest_first_with_name_tiebreak() {
        let tree = TempTree::new("usage-file-sort");
        tree.write("beta.txt", b"1234");
        tree.write("Alpha.txt", b"1234");
        tree.write("big.bin", &[0u8; 32]);
        let cancel = AtomicBool::new(false);
        let usage = scan_folder_map(&[tree.root.clone()], &cancel).usage;
        let names: Vec<&str> = usage.roots[0]
            .file_entries
            .iter()
            .map(|file| file.name.as_str())
            .collect();
        assert_eq!(names, vec!["big.bin", "Alpha.txt", "beta.txt"]);
        assert!(usage.roots[0]
            .file_entries
            .iter()
            .all(|file| !file.deleted));
    }

    #[test]
    fn folder_map_scan_matches_combined_usage_totals() {
        let tree = TempTree::new("map");
        tree.write("a.bin", &[0u8; 100]);
        tree.write("sub/b.bin", &[0u8; 300]);
        let cancel = AtomicBool::new(false);
        let combined = scan_large_and_usage(&[tree.root.clone()], 10, &cancel);
        let map = scan_folder_map(&[tree.root.clone()], &cancel);
        assert_eq!(map.mft_error, None);
        assert_eq!(map.usage.total_bytes, combined.usage.total_bytes);
        assert_eq!(map.usage.total_files, combined.usage.total_files);
        assert_eq!(map.usage.roots.len(), 1);
        assert_eq!(map.usage.roots[0].size, 400);
        assert_eq!(map.usage.roots[0].files, 2);
        assert_eq!(map.usage.roots[0].file_entries.len(), 1);
        assert_eq!(map.usage.roots[0].file_entries[0].name, "a.bin");
        assert_eq!(map.usage.roots[0].children[0].file_entries[0].name, "b.bin");
        assert!(!map.usage.cancelled);
    }

    #[test]
    fn treemap_rects_stay_inside_and_keep_areas() {
        let weights = [50.0, 30.0, 15.0, 5.0];
        let rects = squarify_rects(&weights, 10.0, 20.0, 200.0, 100.0);
        assert_eq!(rects.len(), 4);
        let total_area: f32 = rects.iter().map(|rect| rect.w * rect.h).sum();
        assert!((total_area - 20_000.0).abs() < 1.0);
        for (rect, weight) in rects.iter().zip(weights) {
            assert!(rect.x >= 9.99 && rect.y >= 19.99, "{rect:?}");
            assert!(rect.x + rect.w <= 210.01 && rect.y + rect.h <= 120.01, "{rect:?}");
            let expected = 20_000.0 * (weight as f32 / 100.0);
            assert!((rect.w * rect.h - expected).abs() < 2.0, "{rect:?}");
        }
        for (index, first) in rects.iter().enumerate() {
            for second in rects.iter().skip(index + 1) {
                let overlap_w = (first.x + first.w).min(second.x + second.w) - first.x.max(second.x);
                let overlap_h = (first.y + first.h).min(second.y + second.h) - first.y.max(second.y);
                assert!(overlap_w <= 0.01 || overlap_h <= 0.01, "{first:?} overlaps {second:?}");
            }
        }
        assert!(squarify_rects(&[], 0.0, 0.0, 100.0, 100.0).is_empty());
        let zero = squarify_rects(&[0.0, 0.0], 0.0, 0.0, 100.0, 100.0);
        assert_eq!(zero.len(), 2);
        assert!(zero.iter().all(|rect| rect.w == 0.0 && rect.h == 0.0));
    }

    #[test]
    fn treemap_chunks_nest_folders_and_only_mark_deleted_file_leaf() {
        let mut apps = usage_node(
            PathBuf::from("root").join("apps"),
            "apps",
            1000,
            2,
            Vec::new(),
            vec![
                usage_file("big.bin", 600, false),
                usage_file("gone.bin", 400, true),
            ],
        );
        apps.deleted = true;
        apps.deleted_files = 1;
        let docs = usage_node(
            PathBuf::from("root").join("docs"),
            "docs",
            500,
            1,
            Vec::new(),
            vec![usage_file("readme.txt", 500, false)],
        );
        let root = usage_node(
            PathBuf::from("root"),
            "root",
            1500,
            3,
            vec![apps, docs],
            Vec::new(),
        );
        let chunks = usage_treemap_chunks(&root, 0.0, 0.0, 200.0, 100.0);
        assert_eq!(chunks.len(), 5);
        let apps_index = chunks
            .iter()
            .position(|chunk| chunk.kind == TreemapChunkKind::Folder && chunk.folder.name == "apps")
            .expect("apps folder chunk");
        let apps_chunk = &chunks[apps_index];
        assert_eq!(apps_chunk.depth, 0);
        assert!(apps_chunk.parent.is_none());
        assert!(!apps_chunk.deleted);
        assert!(!apps_chunk.removed);
        assert!(apps_chunk.deleted_inside);
        assert!(!apps_chunk.unshown_deleted);
        assert_eq!(apps_chunk.item_count, 2);
        assert_eq!(apps_chunk.size, 1000);
        let docs_chunk = chunks
            .iter()
            .find(|chunk| chunk.kind == TreemapChunkKind::Folder && chunk.folder.name == "docs")
            .expect("docs folder chunk");
        assert_eq!(docs_chunk.depth, 0);
        assert!(docs_chunk.parent.is_none());
        assert!(!docs_chunk.deleted);
        assert!(!docs_chunk.deleted_inside);
        assert_ne!(apps_chunk.top_index, docs_chunk.top_index);
        let apps_children: Vec<_> = chunks
            .iter()
            .filter(|chunk| chunk.parent.is_some_and(|parent| parent.name == "apps"))
            .collect();
        assert_eq!(apps_children.len(), 2);
        let first_nested_index = chunks
            .iter()
            .position(|chunk| chunk.parent.is_some_and(|parent| parent.name == "apps"))
            .expect("nested apps chunk");
        assert!(apps_index < first_nested_index);
        assert!(treemap_folder_header(0, apps_chunk.kind, apps_chunk.rect) > 0.0);
        assert_eq!(apps_chunk.header_height, TREEMAP_TOP_FOLDER_HEADER);
        assert!(apps_chunk.has_children);
        for chunk in &apps_children {
            assert_eq!(chunk.depth, 1);
            assert_eq!(chunk.top_index, apps_chunk.top_index);
            assert!(chunk.rect.x >= apps_chunk.rect.x - 0.01);
            assert!(chunk.rect.y >= apps_chunk.rect.y + TREEMAP_TOP_FOLDER_HEADER - 0.01);
            assert!(chunk.rect.x + chunk.rect.w <= apps_chunk.rect.x + apps_chunk.rect.w + 0.01);
            assert!(chunk.rect.y + chunk.rect.h <= apps_chunk.rect.y + apps_chunk.rect.h + 0.01);
        }
        let gone = apps_children
            .iter()
            .find(|chunk| chunk.kind == TreemapChunkKind::File && chunk.file_index == Some(1))
            .expect("gone file chunk");
        assert!(gone.deleted);
        assert!(gone.deleted_inside);
        assert!(!gone.unshown_deleted);
        assert!(!gone.removed);
        assert_eq!(gone.size, 400);
        assert_eq!(gone.item_count, 1);
        assert_eq!(
            gone.folder.file_entries[gone.file_index.unwrap()].name,
            "gone.bin"
        );
        let big = apps_children
            .iter()
            .find(|chunk| chunk.kind == TreemapChunkKind::File && chunk.file_index == Some(0))
            .expect("big file chunk");
        assert!(!big.deleted);
        assert!(!big.deleted_inside);
        assert_eq!(big.size, 600);
        assert_eq!(big.item_count, 1);
        assert_eq!(
            big.folder.file_entries[big.file_index.unwrap()].name,
            "big.bin"
        );
        let docs_children: Vec<_> = chunks
            .iter()
            .filter(|chunk| chunk.parent.is_some_and(|parent| parent.name == "docs"))
            .collect();
        assert_eq!(docs_children.len(), 1);
        assert_eq!(docs_children[0].depth, 1);
        assert_eq!(docs_children[0].top_index, docs_chunk.top_index);
        assert!(!docs_children[0].deleted);
        assert_eq!(chunks.iter().filter(|chunk| chunk.deleted).count(), 1);
    }

    #[test]
    fn treemap_chunks_keep_nesting_in_short_top_level_folders() {
        let sub = usage_node(
            PathBuf::from("root").join("sub"),
            "sub",
            1000,
            1,
            Vec::new(),
            vec![usage_file("a.bin", 1000, false)],
        );
        let root = usage_node(
            PathBuf::from("root"),
            "root",
            1000,
            1,
            vec![sub],
            Vec::new(),
        );
        let chunks = usage_treemap_chunks(&root, 0.0, 0.0, 200.0, 40.0);
        let folder = chunks
            .iter()
            .find(|chunk| chunk.depth == 0 && chunk.kind == TreemapChunkKind::Folder)
            .expect("top-level folder chunk");
        assert_eq!(treemap_folder_header(0, folder.kind, folder.rect), 0.0);
        assert_eq!(folder.header_height, 0.0);
        assert!(folder.has_children);
        assert!(chunks
            .iter()
            .any(|chunk| chunk.depth == 1 && chunk.kind == TreemapChunkKind::File));
    }

    #[test]
    fn treemap_chunks_give_nested_split_folders_a_header() {
        let movies = usage_node(
            PathBuf::from("root").join("top").join("movies"),
            "movies",
            2000,
            2,
            Vec::new(),
            vec![
                usage_file("a.bin", 1200, false),
                usage_file("b.bin", 800, false),
            ],
        );
        let top = usage_node(
            PathBuf::from("root").join("top"),
            "top",
            2000,
            2,
            vec![movies],
            Vec::new(),
        );
        let root = usage_node(
            PathBuf::from("root"),
            "root",
            2000,
            2,
            vec![top],
            Vec::new(),
        );
        let chunks = usage_treemap_chunks(&root, 0.0, 0.0, 400.0, 300.0);
        let top_chunk = chunks
            .iter()
            .find(|chunk| chunk.depth == 0 && chunk.folder.name == "top")
            .expect("top folder chunk");
        assert_eq!(top_chunk.header_height, TREEMAP_TOP_FOLDER_HEADER);
        assert!(top_chunk.has_children);
        let movies_chunk = chunks
            .iter()
            .find(|chunk| chunk.depth == 1 && chunk.folder.name == "movies")
            .expect("nested movies folder chunk");
        assert_eq!(movies_chunk.kind, TreemapChunkKind::Folder);
        assert_eq!(movies_chunk.header_height, TREEMAP_NESTED_FOLDER_HEADER);
        assert!(movies_chunk.has_children);
        let nested_files: Vec<_> = chunks.iter().filter(|chunk| chunk.depth == 2).collect();
        assert_eq!(nested_files.len(), 2);
        for file in nested_files {
            assert_eq!(file.parent.map(|parent| parent.name.as_str()), Some("movies"));
            assert!(file.rect.x >= movies_chunk.rect.x - 0.01);
            assert!(file.rect.y >= movies_chunk.rect.y + TREEMAP_NESTED_FOLDER_HEADER - 0.01);
            assert!(file.rect.x + file.rect.w <= movies_chunk.rect.x + movies_chunk.rect.w + 0.01);
            assert!(file.rect.y + file.rect.h <= movies_chunk.rect.y + movies_chunk.rect.h + 0.01);
        }
    }

    #[test]
    fn treemap_chunks_do_not_subdivide_removed_folders() {
        let mut old = usage_node(
            PathBuf::from("root").join("old"),
            "old",
            800,
            1,
            Vec::new(),
            vec![usage_file("inside.bin", 800, false)],
        );
        old.removed = true;
        old.deleted = true;
        let root = usage_node(
            PathBuf::from("root"),
            "root",
            800,
            1,
            vec![old],
            Vec::new(),
        );
        let chunks = usage_treemap_chunks(&root, 10.0, 20.0, 300.0, 120.0);
        assert_eq!(chunks.len(), 1);
        let chunk = &chunks[0];
        assert_eq!(chunk.kind, TreemapChunkKind::Folder);
        assert_eq!(chunk.folder.name, "old");
        assert!(chunk.removed);
        assert!(chunk.deleted);
        assert!(chunk.deleted_inside);
        assert!(!chunk.unshown_deleted);
        assert!(chunk.parent.is_none());
        assert!(!chunk.has_children);
    }

    #[test]
    fn treemap_small_nested_folders_get_compact_headers() {
        let rect = TreemapRect {
            x: 0.0,
            y: 0.0,
            w: 51.0,
            h: 47.0,
        };
        assert_eq!(
            treemap_folder_header(0, TreemapChunkKind::Folder, rect),
            0.0
        );
        assert_eq!(
            treemap_folder_header(1, TreemapChunkKind::Folder, rect),
            TREEMAP_NESTED_FOLDER_HEADER
        );
        let small = TreemapRect {
            x: 0.0,
            y: 0.0,
            w: 38.0,
            h: 40.0,
        };
        assert_eq!(
            treemap_folder_header(1, TreemapChunkKind::Folder, small),
            TREEMAP_NESTED_FOLDER_HEADER
        );
        let tiny = TreemapRect {
            x: 0.0,
            y: 0.0,
            w: 30.0,
            h: 30.0,
        };
        assert_eq!(
            treemap_folder_header(1, TreemapChunkKind::Folder, tiny),
            0.0
        );
    }

    #[test]
    fn treemap_masterchef_sized_nested_folder_keeps_header_and_children() {
        let small = usage_node(
            PathBuf::from("root").join("top").join("small"),
            "small",
            2000,
            2,
            Vec::new(),
            vec![
                usage_file("a.bin", 1200, false),
                usage_file("b.bin", 800, false),
            ],
        );
        let top = usage_node(
            PathBuf::from("root").join("top"),
            "top",
            2000,
            2,
            vec![small],
            Vec::new(),
        );
        let root = usage_node(
            PathBuf::from("root"),
            "root",
            2000,
            2,
            vec![top],
            Vec::new(),
        );
        let chunks = usage_treemap_chunks(&root, 0.0, 0.0, 51.0, 47.0);
        assert_eq!(chunks.len(), 4);
        let top_chunk = chunks
            .iter()
            .find(|chunk| chunk.depth == 0 && chunk.folder.name == "top")
            .expect("top folder chunk");
        assert_eq!(top_chunk.header_height, 0.0);
        assert!(top_chunk.has_children);
        let small_chunk = chunks
            .iter()
            .find(|chunk| chunk.depth == 1 && chunk.folder.name == "small")
            .expect("small nested folder chunk");
        assert_eq!(small_chunk.kind, TreemapChunkKind::Folder);
        assert_eq!(small_chunk.header_height, TREEMAP_NESTED_FOLDER_HEADER);
        assert!(small_chunk.has_children);
        assert!((small_chunk.rect.w - 51.0).abs() < 0.01);
        assert!((small_chunk.rect.h - 47.0).abs() < 0.01);
        let nested_files: Vec<_> = chunks.iter().filter(|chunk| chunk.depth == 2).collect();
        assert_eq!(nested_files.len(), 2);
        for file in nested_files {
            assert_eq!(file.parent.map(|parent| parent.name.as_str()), Some("small"));
            assert!(file.rect.x >= small_chunk.rect.x - 0.01);
            assert!(file.rect.y >= small_chunk.rect.y + TREEMAP_NESTED_FOLDER_HEADER - 0.01);
            assert!(file.rect.x + file.rect.w <= small_chunk.rect.x + small_chunk.rect.w + 0.01);
            assert!(file.rect.y + file.rect.h <= small_chunk.rect.y + small_chunk.rect.h + 0.01);
        }
    }

    #[test]
    fn treemap_fair_chunk_budget_keeps_later_big_folders_visible() {
        let movie_files = |genre: usize| -> Vec<UsageFile> {
            (0..900)
                .map(|index| {
                    usage_file(
                        &format!("movie-{genre}-{index:04}.mkv"),
                        100,
                        false,
                    )
                })
                .collect()
        };
        let genres: Vec<UsageNode> = (0..7)
            .map(|genre| {
                usage_node(
                    PathBuf::from("root").join("jellyfin").join("movies").join(format!("genre-{genre}")),
                    &format!("genre-{genre}"),
                    90_000,
                    900,
                    Vec::new(),
                    movie_files(genre),
                )
            })
            .collect();
        let movies = usage_node(
            PathBuf::from("root").join("jellyfin").join("movies"),
            "movies",
            630_000,
            6300,
            genres,
            Vec::new(),
        );
        let shows: Vec<UsageNode> = (0..3)
            .map(|show| {
                let seasons: Vec<UsageNode> = (1..=2)
                    .map(|season| {
                        let episodes: Vec<UsageFile> = (0..20)
                            .map(|episode| {
                                usage_file(
                                    &format!("s{show}-e{season}-{episode:02}.mkv"),
                                    1750,
                                    false,
                                )
                            })
                            .collect();
                        usage_node(
                            PathBuf::from("root").join("jellyfin").join("shows").join(format!("show-{show}")).join(format!("season-{season}")),
                            &format!("season-{season}"),
                            35_000,
                            20,
                            Vec::new(),
                            episodes,
                        )
                    })
                    .collect();
                usage_node(
                    PathBuf::from("root").join("jellyfin").join("shows").join(format!("show-{show}")),
                    &format!("show-{show}"),
                    70_000,
                    40,
                    seasons,
                    Vec::new(),
                )
            })
            .collect();
        let shows = usage_node(
            PathBuf::from("root").join("jellyfin").join("shows"),
            "shows",
            210_000,
            120,
            shows,
            Vec::new(),
        );
        let jellyfin = usage_node(
            PathBuf::from("root").join("jellyfin"),
            "jellyfin",
            840_000,
            6420,
            vec![movies, shows],
            Vec::new(),
        );
        let root = usage_node(
            PathBuf::from("root"),
            "root",
            840_000,
            6420,
            vec![jellyfin],
            Vec::new(),
        );
        let chunks = usage_treemap_chunks(&root, 0.0, 0.0, 1200.0, 300.0);
        assert!(chunks.len() <= TREEMAP_MAX_CHUNKS);
        let shows_chunk = chunks
            .iter()
            .find(|chunk| chunk.depth == 1 && chunk.folder.name == "shows")
            .expect("shows folder chunk");
        assert_eq!(shows_chunk.kind, TreemapChunkKind::Folder);
        assert!(shows_chunk.has_children);
        assert_eq!(shows_chunk.header_height, TREEMAP_NESTED_FOLDER_HEADER);
        for show in 0..3 {
            let show_name = format!("show-{show}");
            let show_chunk = chunks
                .iter()
                .find(|chunk| {
                    chunk.depth == 2
                        && chunk.kind == TreemapChunkKind::Folder
                        && chunk.folder.name == show_name
                })
                .unwrap_or_else(|| panic!("missing {show_name} chunk"));
            assert!(show_chunk.has_children);
            assert_eq!(show_chunk.header_height, TREEMAP_NESTED_FOLDER_HEADER);
        }
        assert!(chunks.iter().any(|chunk| {
            chunk.depth == 4
                && chunk.kind == TreemapChunkKind::File
                && chunk.folder.name == "season-1"
        }));
    }

    #[test]
    fn treemap_folders_keep_child_slots_when_direct_files_exceed_budget() {
        let collection_files = || {
            vec![
                usage_file("a.mkv", 1000, false),
                usage_file("b.mkv", 1000, false),
            ]
        };
        let collections: Vec<UsageNode> = (0..20)
            .map(|index| {
                usage_node(
                    PathBuf::from("root").join("movies").join(format!("collection-{index}")),
                    &format!("collection-{index}"),
                    2000,
                    2,
                    Vec::new(),
                    collection_files(),
                )
            })
            .collect();
        let movie_files: Vec<UsageFile> = (0..4000)
            .map(|index| usage_file(&format!("meta-{index:04}.jpg"), 10, false))
            .collect();
        let movies = usage_node(
            PathBuf::from("root").join("movies"),
            "movies",
            120_000,
            4040,
            collections,
            movie_files,
        );
        let shows: Vec<UsageNode> = (0..20)
            .map(|show| {
                let files: Vec<UsageFile> = (0..200)
                    .map(|episode| usage_file(&format!("e{episode:03}.mkv"), 10, false))
                    .collect();
                usage_node(
                    PathBuf::from("root").join("shows").join(format!("show-{show}")),
                    &format!("show-{show}"),
                    2000,
                    200,
                    Vec::new(),
                    files,
                )
            })
            .collect();
        let shows = usage_node(
            PathBuf::from("root").join("shows"),
            "shows",
            40_000,
            4000,
            shows,
            Vec::new(),
        );
        let root = usage_node(
            PathBuf::from("root"),
            "root",
            160_000,
            8040,
            vec![movies, shows],
            Vec::new(),
        );
        let chunks = usage_treemap_chunks(&root, 0.0, 0.0, 1200.0, 300.0);
        assert!(chunks.len() <= TREEMAP_MAX_CHUNKS);
        let collections: Vec<_> = chunks
            .iter()
            .filter(|chunk| chunk.depth == 1 && chunk.folder.name.starts_with("collection-"))
            .collect();
        assert_eq!(collections.len(), 20);
        for collection in collections {
            assert!(collection.has_children);
            assert_eq!(collection.header_height, TREEMAP_NESTED_FOLDER_HEADER);
        }
        let shows_chunk = chunks
            .iter()
            .find(|chunk| chunk.depth == 0 && chunk.folder.name == "shows")
            .expect("shows folder chunk");
        assert!(shows_chunk.has_children);
    }

    #[test]
    fn treemap_chunks_mark_unshown_deleted_folder() {
        let mut app = usage_node(
            PathBuf::from("root").join("app"),
            "app",
            500,
            1,
            Vec::new(),
            vec![usage_file("gone.bin", 500, true)],
        );
        app.deleted = true;
        app.deleted_files = 1;
        let root = usage_node(
            PathBuf::from("root"),
            "root",
            500,
            1,
            vec![app],
            Vec::new(),
        );
        // Too small to draw the child file chunk at this zoom, so the folder
        // stays its normal color and gets the hidden-deletion marker flag.
        let chunks = usage_treemap_chunks(&root, 0.0, 0.0, 16.0, 10.0);
        assert_eq!(chunks.len(), 1);
        let chunk = &chunks[0];
        assert_eq!(chunk.kind, TreemapChunkKind::Folder);
        assert!(!chunk.deleted);
        assert!(chunk.deleted_inside);
        assert!(chunk.unshown_deleted);
        assert!(!chunk.removed);
    }

    #[test]
    fn treemap_chunks_mark_deleted_item_in_aggregate() {
        let count = TREEMAP_MAX_ITEMS + 100;
        let files: Vec<UsageFile> = (0..count)
            .map(|index| {
                usage_file(
                    &format!("f{index:04}.bin"),
                    10_000 - index as u64,
                    index == TREEMAP_MAX_ITEMS + 4,
                )
            })
            .collect();
        let total_size: u64 = files.iter().map(|file| file.size).sum();
        let mut root = usage_node(
            PathBuf::from("root"),
            "root",
            total_size,
            count as u64,
            Vec::new(),
            files,
        );
        root.deleted = true;
        root.deleted_files = 1;
        let chunks = usage_treemap_chunks(&root, 0.0, 0.0, 400.0, 200.0);
        assert_eq!(chunks.len(), TREEMAP_MAX_ITEMS);
        let other = chunks
            .iter()
            .find(|chunk| chunk.kind == TreemapChunkKind::Other)
            .expect("aggregate other chunk");
        assert_eq!(other.item_count, (count - (TREEMAP_MAX_ITEMS - 1)) as u64);
        assert!(other.deleted);
        assert!(other.deleted_inside);
    }

    #[test]
    fn treemap_chunks_show_deleted_zero_byte_file() {
        let mut root = usage_node(
            PathBuf::from("root"),
            "root",
            0,
            1,
            Vec::new(),
            vec![usage_file("empty.tmp", 0, true)],
        );
        root.deleted = true;
        root.deleted_files = 1;
        let chunks = usage_treemap_chunks(&root, 0.0, 0.0, 120.0, 60.0);
        assert_eq!(chunks.len(), 1);
        let chunk = &chunks[0];
        assert_eq!(chunk.kind, TreemapChunkKind::File);
        assert_eq!(chunk.file_index, Some(0));
        assert_eq!(chunk.size, 0);
        assert!(chunk.deleted);
        assert!(chunk.rect.w > 0.0 && chunk.rect.h > 0.0);
        assert!(chunk.rect.x >= -0.01 && chunk.rect.y >= -0.01);
        assert!(chunk.rect.x + chunk.rect.w <= 120.01);
        assert!(chunk.rect.y + chunk.rect.h <= 60.01);
    }

    #[test]
    fn treemap_chunks_handle_empty_folders_and_bad_bounds() {
        let empty = usage_node(
            PathBuf::from("root"),
            "root",
            0,
            0,
            Vec::new(),
            Vec::new(),
        );
        assert!(usage_treemap_chunks(&empty, 0.0, 0.0, 200.0, 100.0).is_empty());
        let root = usage_node(
            PathBuf::from("root"),
            "root",
            10,
            1,
            Vec::new(),
            vec![usage_file("a.bin", 10, false)],
        );
        assert!(usage_treemap_chunks(&root, 0.0, 0.0, 0.0, 100.0).is_empty());
        assert!(usage_treemap_chunks(&root, 0.0, 0.0, -10.0, 100.0).is_empty());
        assert!(usage_treemap_chunks(&root, 0.0, 0.0, 100.0, -1.0).is_empty());
    }

    #[test]
    fn treemap_chunks_cap_large_folders_with_other_aggregate() {
        let count = TREEMAP_MAX_ITEMS + 100;
        let files: Vec<UsageFile> = (0..count)
            .map(|index| usage_file(&format!("f{index:04}.bin"), 10_000 - index as u64, false))
            .collect();
        let omitted_size: u64 = files[TREEMAP_MAX_ITEMS - 1..]
            .iter()
            .map(|file| file.size)
            .sum();
        let total_size: u64 = files.iter().map(|file| file.size).sum();
        let root = usage_node(
            PathBuf::from("root"),
            "root",
            total_size,
            count as u64,
            Vec::new(),
            files,
        );
        let chunks = usage_treemap_chunks(&root, 0.0, 0.0, 400.0, 200.0);
        assert_eq!(chunks.len(), TREEMAP_MAX_ITEMS);
        let other = chunks
            .iter()
            .find(|chunk| chunk.kind == TreemapChunkKind::Other)
            .expect("aggregate other chunk");
        assert_eq!(other.item_count, (count - (TREEMAP_MAX_ITEMS - 1)) as u64);
        assert_eq!(other.size, omitted_size);
        assert_eq!(other.folder.name, "root");
        assert_eq!(other.depth, 0);
        assert!(!other.deleted);
        assert!(!other.deleted_inside);
        assert_eq!(
            chunks
                .iter()
                .filter(|chunk| chunk.kind == TreemapChunkKind::File)
                .count(),
            TREEMAP_MAX_ITEMS - 1
        );
        for (index, chunk) in chunks.iter().enumerate() {
            assert_eq!(chunk.depth, 0);
            assert_eq!(chunk.top_index, index);
        }
    }

    #[test]
    fn treemap_chunks_cover_trimmed_levels_with_other_blocks() {
        let files_per_folder = 4000usize;
        let folder = |name: &str| {
            let files: Vec<UsageFile> = (0..files_per_folder)
                .map(|index| usage_file(&format!("f{index:04}.bin"), 2 * files_per_folder as u64 - index as u64, false))
                .collect();
            let size: u64 = files.iter().map(|file| file.size).sum();
            usage_node(
                PathBuf::from("root").join(name),
                name,
                size,
                files_per_folder as u64,
                Vec::new(),
                files,
            )
        };
        let movies = folder("movies");
        let shows = folder("shows");
        let total_size = movies.size + shows.size;
        let root = usage_node(
            PathBuf::from("root"),
            "root",
            total_size,
            (files_per_folder * 2) as u64,
            vec![movies, shows],
            Vec::new(),
        );
        let chunks = usage_treemap_chunks(&root, 0.0, 0.0, 1200.0, 600.0);
        assert!(chunks.len() <= TREEMAP_MAX_CHUNKS);
        assert_eq!(chunks.len(), TREEMAP_MAX_CHUNKS);
        let top_size: u64 = chunks
            .iter()
            .filter(|chunk| chunk.depth == 0)
            .map(|chunk| chunk.size)
            .sum();
        assert_eq!(top_size, root.size);
        let others: Vec<_> = chunks
            .iter()
            .filter(|chunk| chunk.kind == TreemapChunkKind::Other)
            .collect();
        assert_eq!(others.len(), 2);
        for folder in chunks.iter().filter(|chunk| chunk.depth == 0) {
            assert_eq!(folder.kind, TreemapChunkKind::Folder);
            assert!(folder.has_children);
            let children: Vec<_> = chunks
                .iter()
                .filter(|chunk| {
                    chunk.depth == 1
                        && chunk
                            .parent
                            .is_some_and(|parent| parent.path == folder.folder.path)
                })
                .collect();
            let child_size: u64 = children.iter().map(|chunk| chunk.size).sum();
            assert_eq!(child_size, folder.size);
            assert!(children
                .iter()
                .any(|chunk| chunk.kind == TreemapChunkKind::Other));
            let child_bounds = treemap_child_bounds(folder.header_height, folder.rect);
            let child_area: f32 = children
                .iter()
                .map(|chunk| chunk.rect.w.max(0.0) * chunk.rect.h.max(0.0))
                .sum();
            let bounds_area = child_bounds.w.max(0.0) * child_bounds.h.max(0.0);
            assert!(
                (child_area - bounds_area).abs() <= bounds_area * 0.001,
                "trimmed level left a gap: children {child_area}, bounds {bounds_area}"
            );
        }
    }

    #[test]
    fn treemap_one_remaining_slot_aggregates_all_siblings() {
        let root = usage_node(
            PathBuf::from("root"),
            "root",
            1000,
            2,
            Vec::new(),
            vec![usage_file("large.bin", 600, false), usage_file("small.bin", 400, false)],
        );
        let mut chunks = Vec::new();
        layout_treemap_level(
            &root,
            0,
            None,
            TreemapRect {
                x: 10.0,
                y: 20.0,
                w: 300.0,
                h: 150.0,
            },
            1,
            &mut chunks,
        );
        assert_eq!(chunks.len(), 1);
        let other = &chunks[0];
        assert_eq!(other.kind, TreemapChunkKind::Other);
        assert_eq!(other.size, 1000);
        assert_eq!(other.item_count, 2);
        assert_eq!(other.folder.path, root.path);
        assert_eq!(other.rect, TreemapRect { x: 10.0, y: 20.0, w: 300.0, h: 150.0 });

        let single = usage_node(
            PathBuf::from("single"),
            "single",
            500,
            1,
            Vec::new(),
            vec![usage_file("only.bin", 500, false)],
        );
        let mut one = Vec::new();
        layout_treemap_level(
            &single,
            0,
            None,
            TreemapRect { x: 0.0, y: 0.0, w: 100.0, h: 100.0 },
            1,
            &mut one,
        );
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].kind, TreemapChunkKind::File);
        assert_eq!(one[0].size, 500);
    }

    #[test]
    fn treemap_budget_keeps_removed_folders_ahead_of_files() {
        let active = usage_node(
            PathBuf::from("root").join("keep"),
            "keep",
            100,
            1,
            Vec::new(),
            vec![usage_file("still.bin", 100, false)],
        );
        let mut removed = usage_node(
            PathBuf::from("root").join("gone"),
            "gone",
            400,
            1,
            Vec::new(),
            vec![usage_file("old.bin", 400, false)],
        );
        removed.removed = true;
        let root = usage_node(
            PathBuf::from("root"),
            "root",
            2900,
            5,
            vec![active, removed],
            vec![
                usage_file("a.bin", 900, false),
                usage_file("b.bin", 800, false),
                usage_file("c.bin", 700, false),
            ],
        );
        let mut chunks = Vec::new();
        layout_treemap_level(
            &root,
            0,
            None,
            TreemapRect { x: 0.0, y: 0.0, w: 600.0, h: 300.0 },
            4,
            &mut chunks,
        );
        let top: Vec<_> = chunks.iter().filter(|chunk| chunk.depth == 0).collect();
        assert_eq!(top.len(), 3);
        assert!(top
            .iter()
            .any(|chunk| chunk.kind == TreemapChunkKind::Folder
                && chunk.removed
                && chunk.size == 400));
        assert!(top
            .iter()
            .any(|chunk| chunk.kind == TreemapChunkKind::Folder
                && !chunk.removed
                && chunk.size == 100));
        let other = top
            .iter()
            .find(|chunk| chunk.kind == TreemapChunkKind::Other)
            .expect("trimmed other block");
        assert_eq!(other.size, 2400);
        assert_eq!(other.item_count, 3);
        let top_size: u64 = top.iter().map(|chunk| chunk.size).sum();
        assert_eq!(top_size, root.size);
    }

    #[test]
    fn treemap_budget_trimmed_branch_marks_other_deleted() {
        let root = usage_node(
            PathBuf::from("root"),
            "root",
            1900,
            3,
            Vec::new(),
            vec![
                usage_file("large.bin", 1000, false),
                usage_file("deleted.bin", 500, true),
                usage_file("normal.bin", 400, false),
            ],
        );
        let mut chunks = Vec::new();
        layout_treemap_level(
            &root,
            0,
            None,
            TreemapRect { x: 0.0, y: 0.0, w: 400.0, h: 200.0 },
            2,
            &mut chunks,
        );
        assert_eq!(chunks.len(), 2);
        let file = chunks
            .iter()
            .find(|chunk| chunk.kind == TreemapChunkKind::File)
            .expect("kept file");
        assert_eq!(file.size, 1000);
        assert!(!file.deleted);
        let other = chunks
            .iter()
            .find(|chunk| chunk.kind == TreemapChunkKind::Other)
            .expect("trimmed other block");
        assert_eq!(other.size, 900);
        assert_eq!(other.item_count, 2);
        assert!(other.deleted);
        assert!(other.deleted_inside);
        assert!(!other.removed);
    }

    #[test]
    fn delete_refuses_paths_outside_scan_roots() {
        let inside = TempTree::new("inside");
        let outside = TempTree::new("outside");
        let inside_file = inside.write("copy.bin", b"data");
        let outside_file = outside.write("keep.bin", b"data");
        let outcome = delete_files_in_roots(
            &[inside_file.clone(), outside_file.clone()],
            &[inside.root.clone()],
        );
        assert_eq!(outcome.deleted, 1);
        assert_eq!(outcome.skipped, 1);
        assert!(!inside_file.exists());
        assert!(outside_file.exists());
    }

    #[test]
    fn drive_labels_include_windows_volume_names() {
        assert_eq!(format_drive_label(Path::new(r"C:\"), ""), "Drive C:");
        assert_eq!(
            format_drive_label(Path::new(r"C:\"), "Local Disk"),
            "Drive C: Local Disk"
        );
        assert_eq!(
            format_drive_label(Path::new(r"d:\\"), "HDD"),
            "Drive d: HDD"
        );
        assert_eq!(drive_label(Path::new("/tmp/scan")), "/tmp/scan");
    }

    #[test]
    fn folder_delete_scope_checks_roots() {
        let root = PathBuf::from("scan-root");
        let sub = root.join("sub");
        let deep = sub.join("deep");
        let outside = PathBuf::from("elsewhere");
        assert!(!folder_can_delete(&root, std::slice::from_ref(&root)));
        assert!(folder_can_delete(&sub, std::slice::from_ref(&root)));
        assert!(!folder_can_delete(&outside, std::slice::from_ref(&root)));
        assert!(!folder_can_delete(&sub, &[root.clone(), sub.clone()]));
        assert!(!folder_can_delete(&sub, &[root.clone(), deep.clone()]));
        assert!(folder_can_delete(&deep, &[root.clone(), sub.clone()]));

        let drive = PathBuf::from(r"C:\");
        let documents = drive.join("Users").join("Ada").join("Documents");
        let windows = drive.join("Windows");
        assert!(is_filesystem_root(Path::new(r"C:\")));
        assert!(is_filesystem_root(Path::new(r"C:/")));
        assert!(is_filesystem_root(Path::new("\\\\?\\C:\\")));
        assert!(is_filesystem_root(Path::new("/")));
        assert!(!is_filesystem_root(&windows));
        assert!(!is_filesystem_root(Path::new("/tmp/scan")));
        assert!(folder_can_delete(&windows, std::slice::from_ref(&drive)));
        assert!(folder_can_delete(
            &drive.join("Program Files"),
            std::slice::from_ref(&drive)
        ));
        assert!(!folder_can_delete(&drive, std::slice::from_ref(&drive)));
        assert!(!folder_can_delete(&windows, &[drive.clone(), windows.clone()]));
        assert!(!folder_can_delete(&documents, &[drive.clone(), documents.clone()]));
        assert!(folder_can_delete(
            &documents.join("sub"),
            &[drive.clone(), documents.clone()]
        ));
        assert!(folder_within_roots(&windows, std::slice::from_ref(&drive)));
        assert!(!folder_within_roots(&drive, std::slice::from_ref(&drive)));
    }

    #[cfg(windows)]
    #[test]
    fn delete_folder_refuses_whole_drive_root() {
        let outcome = delete_folder_in_roots(Path::new(r"C:\"), &[PathBuf::from(r"C:\")]);
        assert_eq!(outcome.deleted, 0);
        assert!(outcome.skipped >= 1);
        assert!(outcome
            .errors
            .iter()
            .any(|error| error.contains("Refused to delete")));
    }

    #[test]
    fn delete_folder_removes_files_and_subfolders() {
        let root = TempTree::new("folder-delete");
        let target = root.root.join("target");
        let payload = vec![b'z'; 2048];
        let nested = root.write("target/nested/deep.bin", &payload);
        let top = root.write("target/top.bin", &payload);
        let keep = root.write("keep.bin", b"stay");
        let outcome = delete_folder_in_roots(&target, std::slice::from_ref(&root.root));
        assert_eq!(outcome.deleted, 2);
        assert_eq!(outcome.freed_bytes, 4096);
        assert_eq!(outcome.skipped, 0);
        assert!(!target.exists());
        assert!(!nested.exists() && !top.exists());
        assert!(keep.exists());
    }

    #[test]
    fn delete_folder_refuses_protected_paths() {
        let root = TempTree::new("folder-guard");
        let parent = root.root.join("parent");
        let child = parent.join("child");
        fs::create_dir_all(&child).expect("create child root");
        let file = root.write("parent/child/keep.bin", b"keep");
        let as_root = delete_folder_in_roots(&root.root, std::slice::from_ref(&root.root));
        assert_eq!(as_root.deleted, 0);
        assert!(as_root.skipped >= 1);
        assert!(root.root.exists());
        let as_ancestor = delete_folder_in_roots(&parent, &[root.root.clone(), child.clone()]);
        assert_eq!(as_ancestor.deleted, 0);
        assert!(as_ancestor.skipped >= 1);
        assert!(file.exists());
        let outside_root = TempTree::new("folder-outside");
        let outside = delete_folder_in_roots(&outside_root.root, std::slice::from_ref(&root.root));
        assert_eq!(outside.deleted, 0);
        assert!(outside.skipped >= 1);
        assert!(outside_root.root.exists());
    }

    #[test]
    fn usage_totals_follow_deleted_file_and_folder() {
        let tree = TempTree::new("usage-delete");
        let loose = tree.write("loose.bin", &[0u8; 100]);
        tree.write("sub/inner.bin", &[0u8; 300]);
        let cancel = AtomicBool::new(false);
        let mut usage = scan_large_and_usage(&[tree.root.clone()], 10, &cancel).usage;
        assert!(usage_remove_file(&mut usage, &loose, 100));
        assert_eq!(usage.total_bytes, 300);
        assert_eq!(usage.total_files, 1);
        assert_eq!(usage.roots[0].size, 300);
        assert_eq!(usage.roots[0].files, 1);
        let sub = tree.root.join("sub");
        assert!(usage_remove_node(&mut usage, &sub));
        assert_eq!(usage.total_bytes, 0);
        assert_eq!(usage.total_files, 0);
        assert_eq!(usage.roots[0].size, 0);
        assert!(usage.roots[0].children.is_empty());
    }

    #[test]
    fn nested_roots_are_normalized() {
        let outer = PathBuf::from("scan-root");
        let inner = outer.join("inner");
        let deep = inner.join("deep");
        let other = PathBuf::from("other-root");
        let roots = normalize_roots(vec![
            inner.clone(),
            outer.clone(),
            deep,
            other.clone(),
            inner,
        ]);
        assert_eq!(roots, vec![outer, other]);
    }

    #[test]
    fn combined_scan_keeps_small_files_and_largest_list() {
        let tree = TempTree::new("combined");
        tree.write("tiny.txt", b"abc");
        tree.write("nested/small.bin", &[0u8; 64]);
        tree.write("nested/big.bin", &vec![b'b'; 4096]);
        let cancel = AtomicBool::new(false);
        let scan = scan_large_and_usage(&[tree.root.clone()], 2, &cancel);
        assert!(!scan.usage.cancelled);
        assert!(!scan.usage.mft);
        assert_eq!(scan.usage.total_files, 3);
        assert_eq!(scan.usage.total_bytes, 3 + 64 + 4096);
        assert_eq!(scan.large.total_found, 3);
        assert_eq!(scan.large.total_bytes, 3 + 64 + 4096);
        assert!(scan.large.truncated);
        assert_eq!(scan.large.files.len(), 2);
        assert_eq!(scan.large.files[0].size, 4096);
        assert_eq!(scan.large.files[1].size, 64);
        let all = scan_large_and_usage(&[tree.root.clone()], 10, &cancel);
        assert!(!all.large.truncated);
        assert_eq!(all.large.files.len(), 3);
        assert_eq!(all.large.files[2].size, 3);
    }

    #[test]
    fn mark_deleted_flags_folders_ancestors_and_direct_files() {
        let tree = TempTree::new("mark-deleted");
        let loose = tree.write("loose.bin", b"abc");
        tree.write("loose-keep.bin", b"keep");
        tree.write("sub/inner.bin", &[0u8; 32]);
        tree.write("other/keep.bin", &[0u8; 16]);
        let cancel = AtomicBool::new(false);
        let mut usage = scan_large_and_usage(&[tree.root.clone()], 10, &cancel).usage;
        let sub = tree.root.join("sub");
        assert!(usage_mark_deleted(&mut usage, &loose));
        assert_eq!(usage.roots[0].deleted_files, 1);
        assert!(usage.roots[0].deleted);
        assert!(!usage.roots[0].removed);
        let loose_entry = usage.roots[0]
            .file_entries
            .iter()
            .find(|file| file.name == "loose.bin")
            .expect("loose file entry");
        assert!(loose_entry.deleted);
        let keep_entry = usage.roots[0]
            .file_entries
            .iter()
            .find(|file| file.name == "loose-keep.bin")
            .expect("kept file entry");
        assert!(!keep_entry.deleted);
        assert!(usage_mark_deleted(&mut usage, &loose));
        assert_eq!(usage.roots[0].deleted_files, 1);
        let sub_node = usage.roots[0]
            .children
            .iter()
            .find(|node| node.path == sub)
            .expect("sub node");
        assert!(!sub_node.deleted);
        assert_eq!(sub_node.file_entries.len(), 1);
        assert_eq!(sub_node.file_entries[0].name, "inner.bin");
        assert!(!sub_node.file_entries[0].deleted);
        assert!(usage_mark_deleted(&mut usage, &sub));
        assert!(usage.roots[0].deleted);
        let sub_node = usage.roots[0]
            .children
            .iter()
            .find(|node| node.path == sub)
            .expect("sub node");
        assert!(sub_node.removed);
        assert!(sub_node.deleted);
        assert!(!sub_node.file_entries[0].deleted);
        let other_node = usage.roots[0]
            .children
            .iter()
            .find(|node| node.path == tree.root.join("other"))
            .expect("other node");
        assert!(!other_node.deleted);
        assert!(!other_node.removed);
        assert!(!other_node.file_entries[0].deleted);
        assert!(!usage_mark_deleted(
            &mut usage,
            Path::new("elsewhere/outside.bin")
        ));
    }

    #[test]
    fn mark_deleted_uses_matching_leaf_and_falls_back_for_unknown_files() {
        let root_path = PathBuf::from("scan-root");
        let mut usage = UsageScan {
            roots: vec![usage_node(
                root_path.clone(),
                "scan-root",
                100,
                1,
                Vec::new(),
                vec![usage_file("known.bin", 100, false)],
            )],
            total_bytes: 100,
            total_files: 1,
            ..UsageScan::default()
        };
        let upper = root_path.join("KNOWN.BIN");
        assert!(usage_mark_deleted(&mut usage, &upper));
        assert!(usage.roots[0].file_entries[0].deleted);
        assert_eq!(usage.roots[0].deleted_files, 1);
        assert!(usage_mark_deleted(&mut usage, &upper));
        assert_eq!(usage.roots[0].deleted_files, 1);
        let unknown = root_path.join("missing.bin");
        assert!(usage_mark_deleted(&mut usage, &unknown));
        assert_eq!(usage.roots[0].deleted_files, 2);
        assert_eq!(usage.roots[0].file_entries.len(), 1);
        assert!(usage.roots[0].file_entries[0].deleted);
        let chunks = usage_treemap_chunks(&usage.roots[0], 0.0, 0.0, 200.0, 100.0);
        assert_eq!(chunks.len(), 2);
        let marker = chunks
            .iter()
            .find(|chunk| chunk.kind == TreemapChunkKind::DeletedItems)
            .expect("deleted items marker");
        assert!(marker.deleted);
        assert!(marker.deleted_inside);
        assert_eq!(marker.item_count, 1);
        assert_eq!(marker.size, 0);
        assert!(marker.rect.w > 0.0 && marker.rect.h > 0.0);
        let leaf = chunks
            .iter()
            .find(|chunk| chunk.kind == TreemapChunkKind::File)
            .expect("file leaf");
        assert!(leaf.deleted);
    }

    #[cfg(windows)]
    #[test]
    fn delete_folder_skips_junctions_and_keeps_target() {
        use std::os::windows::process::CommandExt;
        let tree = TempTree::new("folder-junction");
        let target = tree.root.join("target");
        let outside = tree.root.join("outside");
        fs::create_dir_all(&target).expect("create target");
        fs::create_dir_all(&outside).expect("create outside");
        tree.write("target/keep.bin", b"inside");
        let victim = tree.write("outside/victim.txt", b"victim");
        let link = target.join("link");
        let status = std::process::Command::new("cmd.exe")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&outside)
            .creation_flags(0x0800_0000)
            .status()
            .expect("run mklink");
        assert!(status.success(), "could not create test junction");
        let outcome = delete_folder_in_roots(&target, std::slice::from_ref(&tree.root));
        assert_eq!(outcome.deleted, 1);
        assert!(outcome.skipped >= 1);
        assert!(victim.exists(), "junction target must stay intact");
        assert!(target.exists(), "folder with a skipped junction stays");
        let _ = fs::remove_dir(&link);
    }
}
