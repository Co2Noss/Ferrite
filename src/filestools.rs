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

/// Short label for a scan drive in the drive dropdown, for example `Drive C:`.
pub fn drive_label(root: &Path) -> String {
    let text = root.to_string_lossy();
    let trimmed = text.trim_end_matches(['\\', '/']);
    if trimmed.len() == 2 && trimmed.ends_with(':') {
        format!("Drive {trimmed}")
    } else {
        text.into_owned()
    }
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

/// One folder in the disk-usage tree. `size` and `files` include all
/// subfolders.
#[derive(Clone, Debug)]
pub struct UsageNode {
    pub path: PathBuf,
    pub name: String,
    pub size: u64,
    pub files: u64,
    pub children: Vec<UsageNode>,
}

#[derive(Clone, Debug, Default)]
pub struct UsageScan {
    pub roots: Vec<UsageNode>,
    pub total_bytes: u64,
    pub total_files: u64,
    pub skipped: u64,
    pub cancelled: bool,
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

/// Find files at or above `min_bytes`, largest first.
pub fn find_large_files(
    roots: &[PathBuf],
    min_bytes: u64,
    max_results: usize,
    cancel: &AtomicBool,
) -> LargeScan {
    let mut skipped = 0u64;
    let (mut files, cancelled) = collect_files(roots, cancel, &mut skipped);
    files.retain(|file| file.size >= min_bytes);
    let total_found = files.len() as u64;
    let total_bytes = files.iter().map(|file| file.size).sum();
    files.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.path.cmp(&b.path)));
    let truncated = files.len() > max_results;
    files.truncate(max_results);
    LargeScan {
        files,
        total_found,
        total_bytes,
        truncated,
        cancelled,
    }
}

fn walk_usage(
    dir: &Path,
    name: String,
    depth: usize,
    cancel: &AtomicBool,
    skipped: &mut u64,
    cancelled: &mut bool,
    node_count: &mut usize,
) -> UsageNode {
    let mut node = UsageNode {
        path: dir.to_path_buf(),
        name,
        size: 0,
        files: 0,
        children: Vec::new(),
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
            );
            node.size = node.size.saturating_add(child.size);
            node.files = node.files.saturating_add(child.files);
            node.children.push(child);
        } else if meta.is_file() {
            node.size = node.size.saturating_add(meta.len());
            node.files = node.files.saturating_add(1);
        }
    }
    node.children.sort_by(|a, b| {
        b.size
            .cmp(&a.size)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    node
}

/// Measure every folder under `roots` for the folder tree and treemap.
/// Sizes include all files, not only large ones. Never follows links.
pub fn scan_usage(roots: &[PathBuf], cancel: &AtomicBool) -> UsageScan {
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
    }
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
/// or `/`. Folder deletion is disabled during whole-drive scans.
fn is_filesystem_root(path: &Path) -> bool {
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

/// True when `path` is a folder inside one of the scanned roots, is not a
/// scanned root itself, does not contain another scanned root, and no scanned
/// root is a whole drive. Whole-drive scans never allow folder deletion.
pub fn folder_can_delete(path: &Path, roots: &[PathBuf]) -> bool {
    if roots.iter().any(|root| is_filesystem_root(root)) {
        return false;
    }
    let inside = roots
        .iter()
        .any(|root| path.starts_with(root) && path != root);
    let contains_root = roots.iter().any(|root| root.starts_with(path));
    inside && !contains_root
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
/// inside `roots` and must not contain another scanned root. Folder deletion
/// is refused when any root is a whole drive. Links are never followed or
/// deleted, and locked or inaccessible items are skipped.
pub fn delete_folder_in_roots(path: &Path, roots: &[PathBuf]) -> DeleteOutcome {
    let canonical_roots: Vec<PathBuf> = roots
        .iter()
        .filter_map(|root| fs::canonicalize(root).ok())
        .collect();
    let mut outcome = DeleteOutcome::default();
    let whole_drive = roots.iter().any(|root| is_filesystem_root(root))
        || canonical_roots.iter().any(|root| is_filesystem_root(root));
    if whole_drive {
        outcome.skipped = outcome.skipped.saturating_add(1);
        push_error(
            &mut outcome.errors,
            format!(
                "Refused to delete a folder during a whole-drive scan: {}",
                path.display()
            ),
        );
        return outcome;
    }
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
    let inside = canonical_roots
        .iter()
        .any(|root| canonical.starts_with(root) && canonical != *root);
    let contains_root = canonical_roots
        .iter()
        .any(|root| root.starts_with(&canonical));
    if !inside || contains_root {
        outcome.skipped = outcome.skipped.saturating_add(1);
        push_error(
            &mut outcome.errors,
            format!(
                "Refused to delete a folder outside the scan locations or inside a protected scan location: {}",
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
    fn large_file_scan_filters_and_sorts() {
        let tree = TempTree::new("large");
        tree.write("small.bin", b"1234");
        tree.write("big.bin", &vec![b'a'; 2048]);
        tree.write("bigger.bin", &vec![b'b'; 4096]);
        let cancel = AtomicBool::new(false);
        let scan = find_large_files(&[tree.root.clone()], 1024, 10, &cancel);
        assert!(!scan.truncated);
        assert_eq!(scan.files.len(), 2);
        assert_eq!(scan.files[0].size, 4096);
        assert_eq!(scan.files[1].size, 2048);
    }

    #[test]
    fn builds_usage_tree_with_folder_sizes() {
        let tree = TempTree::new("usage");
        tree.write("a.bin", &[0u8; 100]);
        tree.write("sub/b.bin", &[0u8; 300]);
        tree.write("sub/deep/c.bin", &[0u8; 600]);
        tree.write("other/d.bin", &[0u8; 50]);
        let cancel = AtomicBool::new(false);
        let usage = scan_usage(&[tree.root.clone()], &cancel);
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
    fn drive_labels_are_short() {
        assert_eq!(drive_label(Path::new(r"C:\")), "Drive C:");
        assert_eq!(drive_label(Path::new(r"d:\\")), "Drive d:");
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
        assert!(!folder_can_delete(&windows, std::slice::from_ref(&drive)));
        assert!(!folder_can_delete(&windows, &[drive.clone(), documents.clone()]));
        assert!(!folder_can_delete(&documents, &[drive.clone(), documents.clone()]));
        assert!(!folder_can_delete(
            &documents.join("sub"),
            &[drive.clone(), documents.clone()]
        ));
        assert!(!folder_can_delete(&drive.join("Program Files"), &[drive]));
    }

    #[test]
    fn delete_folder_refuses_whole_drive_scan() {
        let tree = TempTree::new("whole-drive-folder");
        let target = tree.root.join("target");
        let file = tree.write("target/keep.bin", b"keep");
        let outcome = delete_folder_in_roots(&target, &[PathBuf::from(r"C:\"), tree.root.clone()]);
        assert_eq!(outcome.deleted, 0);
        assert_eq!(outcome.skipped, 1);
        assert!(target.exists());
        assert!(file.exists());
        assert!(outcome.errors.iter().any(|error| error.contains("whole-drive")));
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
        let mut usage = scan_usage(&[tree.root.clone()], &cancel);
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
