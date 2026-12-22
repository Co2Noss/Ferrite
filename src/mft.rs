//! Read-only NTFS Master File Table (MFT) scanning.
//!
//! Pure record, runlist, and tree building stay host-tested with synthetic
//! bytes. Reading the raw volume is Windows-only. This module never writes to
//! a disk.

use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};

use crate::filestools::{FileEntry, UsageFile, UsageNode, UsageScan};

const RECORD_MAGIC: [u8; 4] = *b"FILE";
const ATTR_STANDARD_INFORMATION: u32 = 0x10;
const ATTR_ATTRIBUTE_LIST: u32 = 0x20;
const ATTR_FILE_NAME: u32 = 0x30;
const ATTR_DATA: u32 = 0x80;
const ATTR_REPARSE_POINT: u32 = 0xC0;
const ATTR_END: u32 = 0xFFFF_FFFF;
const FLAG_IN_USE: u16 = 0x0001;
const FLAG_DIRECTORY: u16 = 0x0002;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
const FILE_REF_MASK: u64 = 0x0000_FFFF_FFFF_FFFF;
const ROOT_RECORD: u64 = 5;
const NS_DOS: u8 = 2;
const MAX_DEPTH: usize = 64;
const MAX_NODES: usize = 500_000;
const CHUNK_BYTES: usize = 4 * 1024 * 1024;

/// Paths of the NTFS metadata files and folders at the root of a volume.
pub const ROOT_METADATA_NAMES: [&str; 11] = [
    "$MFT",
    "$MFTMirr",
    "$LogFile",
    "$Volume",
    "$AttrDef",
    "$Bitmap",
    "$Boot",
    "$BadClus",
    "$Secure",
    "$UpCase",
    "$Extend",
];

#[derive(Clone, Debug, Default)]
pub struct MftScan {
    pub usage: UsageScan,
    /// Up to the requested number of largest files, largest first.
    pub top_files: Vec<FileEntry>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DataRun {
    lcn: i64,
    clusters: u64,
    sparse: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ParsedName {
    parent: u64,
    name: String,
    namespace: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DataExtent {
    lowest_vcn: u64,
    real_size: u64,
    runs: Vec<DataRun>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ParsedRecord {
    in_use: bool,
    is_dir: bool,
    is_reparse: bool,
    base_record: u64,
    names: Vec<ParsedName>,
    data_size: u64,
    data_extents: Vec<DataExtent>,
    /// Attribute-list entries for the unnamed `$DATA` stream: (lowest VCN, record).
    data_list_refs: Vec<(u64, u64)>,
    /// Real size and data runs of a non-resident `$ATTRIBUTE_LIST` stream,
    /// which is read from the volume after the MFT pass.
    attribute_list_size: u64,
    attribute_list_runs: Vec<DataRun>,
    /// True when a resident `$ATTRIBUTE_LIST` could not be parsed.
    attribute_list_broken: bool,
}

impl ParsedRecord {
    fn usable(&self) -> bool {
        self.in_use
            && self.base_record == 0
            && !self.is_reparse
            && !self.names.is_empty()
    }
}

/// True when `root` is a whole NTFS volume root such as `C:\`.
pub fn is_ntfs_drive_root(root: &Path) -> bool {
    #[cfg(windows)]
    {
        volume::is_ntfs_drive_root(root)
    }
    #[cfg(not(windows))]
    {
        let _ = root;
        false
    }
}

/// Read the MFT of one NTFS drive root. Returns an error with a plain-English
/// reason when the fast scan is not available; the caller then uses a normal
/// folder walk.
pub fn scan_drive(
    root: &Path,
    max_files: usize,
    cancel: &AtomicBool,
) -> Result<MftScan, String> {
    #[cfg(windows)]
    {
        if !crate::filestools::is_filesystem_root(root) {
            return Err(
                "The Master File Table scan only works on a whole local drive such as C:\\."
                    .to_string(),
            );
        }
        let Some(letter) = drive_letter(root) else {
            return Err(
                "The Master File Table scan only works on a local drive letter such as C:\\."
                    .to_string(),
            );
        };
        if !crate::winutil::is_elevated() {
            return Err(
                "Administrator rights are needed to read the NTFS Master File Table.".to_string(),
            );
        }
        if !volume::is_ntfs_drive_root(root) {
            return Err(
                "The Master File Table scan only works on NTFS drives.".to_string(),
            );
        }
        volume::scan_drive_windows(root, letter, max_files, cancel)
    }
    #[cfg(not(windows))]
    {
        let _ = (root, max_files, cancel);
        Err("The NTFS Master File Table scan is only available on Windows.".to_string())
    }
}

fn drive_letter(root: &Path) -> Option<char> {
    let text = root.to_string_lossy();
    let trimmed = text.strip_prefix(r"\\?\").unwrap_or(&text);
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 2
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && trimmed[2..].chars().all(|ch| ch == '\\' || ch == '/')
    {
        return Some(bytes[0].to_ascii_uppercase() as char);
    }
    None
}

fn read_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    let slice = bytes.get(offset..offset.checked_add(2)?)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset.checked_add(4)?)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_u64(bytes: &[u8], offset: usize) -> Option<u64> {
    let slice = bytes.get(offset..offset.checked_add(8)?)?;
    let mut array = [0u8; 8];
    array.copy_from_slice(slice);
    Some(u64::from_le_bytes(array))
}

/// Apply the NTFS update sequence array to one record. Returns false when the
/// record is corrupt or its sector tails do not carry the recorded sequence
/// number.
fn apply_fixups(record: &mut [u8], sector_size: usize) -> bool {
    if record.len() < 8 || sector_size < 16 {
        return false;
    }
    let Some(usa_offset) = read_u16(record, 4).map(|value| value as usize) else {
        return false;
    };
    let Some(usa_count) = read_u16(record, 6).map(|value| value as usize) else {
        return false;
    };
    if usa_count < 2 {
        return false;
    }
    let sector_count = usa_count - 1;
    if sector_count.checked_mul(sector_size) != Some(record.len()) {
        return false;
    }
    let Some(usa_bytes) = usa_count.checked_mul(2) else {
        return false;
    };
    let Some(usa_end) = usa_offset.checked_add(usa_bytes) else {
        return false;
    };
    if usa_offset < 8 || usa_end > record.len() {
        return false;
    }
    let mut usa = [0u8; 1024];
    if usa_bytes > usa.len() {
        return false;
    }
    usa[..usa_bytes].copy_from_slice(&record[usa_offset..usa_end]);
    let usn = [usa[0], usa[1]];
    for index in 0..sector_count {
        let end = (index + 1) * sector_size;
        if record[end - 2] != usn[0] || record[end - 1] != usn[1] {
            return false;
        }
        let replacement = 2 + index * 2;
        record[end - 2] = usa[replacement];
        record[end - 1] = usa[replacement + 1];
    }
    true
}

fn read_unsigned(bytes: &[u8]) -> u64 {
    let mut value = 0u64;
    for (index, byte) in bytes.iter().enumerate() {
        value |= (*byte as u64) << (index * 8);
    }
    value
}

fn read_signed(bytes: &[u8]) -> i64 {
    let mut value = 0u64;
    for (index, byte) in bytes.iter().enumerate() {
        value |= (*byte as u64) << (index * 8);
    }
    let bits = bytes.len() * 8;
    if bits > 0 && bits < 64 && (value & (1u64 << (bits - 1))) != 0 {
        value |= !0u64 << bits;
    }
    value as i64
}

/// Decode an NTFS data runlist into absolute LCN extents.
fn decode_runlist(bytes: &[u8]) -> Vec<DataRun> {
    let mut runs = Vec::new();
    let mut pos = 0usize;
    let mut lcn: i64 = 0;
    while pos < bytes.len() {
        let header = bytes[pos];
        pos += 1;
        if header == 0 {
            break;
        }
        let length_size = (header & 0x0F) as usize;
        let offset_size = (header >> 4) as usize;
        if length_size == 0 || length_size > 8 || offset_size > 8 {
            break;
        }
        let Some(end) = pos
            .checked_add(length_size)
            .and_then(|value| value.checked_add(offset_size))
        else {
            break;
        };
        if end > bytes.len() {
            break;
        }
        let clusters = read_unsigned(&bytes[pos..pos + length_size]);
        pos += length_size;
        if clusters == 0 {
            break;
        }
        if offset_size == 0 {
            runs.push(DataRun {
                lcn: 0,
                clusters,
                sparse: true,
            });
        } else {
            let delta = read_signed(&bytes[pos..pos + offset_size]);
            pos += offset_size;
            lcn = lcn.saturating_add(delta);
            runs.push(DataRun {
                lcn,
                clusters,
                sparse: false,
            });
        }
    }
    runs
}

fn resident_value(attr: &[u8]) -> Option<&[u8]> {
    if attr.len() < 0x18 || attr[8] != 0 {
        return None;
    }
    let value_len = read_u32(attr, 0x10)? as usize;
    let value_off = read_u16(attr, 0x14)? as usize;
    if value_off < 0x18 {
        return None;
    }
    attr.get(value_off..value_off.checked_add(value_len)?)
}

fn parse_attribute_list(value: &[u8]) -> Option<Vec<(u64, u64)>> {
    let mut refs = Vec::new();
    let mut offset = 0usize;
    while offset < value.len() {
        if offset + 0x1A > value.len() {
            return None;
        }
        let entry_len = read_u16(value, offset + 4)? as usize;
        if entry_len < 0x1A || entry_len > value.len() - offset {
            return None;
        }
        let entry = &value[offset..offset + entry_len];
        let attr_type = read_u32(entry, 0)?;
        let name_len = entry[6];
        let lowest_vcn = read_u64(entry, 0x08)?;
        let record = read_u64(entry, 0x10)? & FILE_REF_MASK;
        if attr_type == ATTR_DATA && name_len == 0 {
            refs.push((lowest_vcn, record));
        }
        offset += entry_len;
    }
    Some(refs)
}

fn parse_record(record: &mut [u8], sector_size: usize) -> Option<ParsedRecord> {
    if record.len() < 0x30 {
        return None;
    }
    if !apply_fixups(record, sector_size) {
        return None;
    }
    if record.get(0..4) != Some(&RECORD_MAGIC) {
        return None;
    }
    let flags = read_u16(record, 0x16)?;
    let in_use = flags & FLAG_IN_USE != 0;
    let is_dir = flags & FLAG_DIRECTORY != 0;
    let base_record = read_u64(record, 0x20)? & FILE_REF_MASK;
    if !in_use {
        return Some(ParsedRecord {
            in_use,
            is_dir,
            is_reparse: false,
            base_record,
            names: Vec::new(),
            data_size: 0,
            data_extents: Vec::new(),
            data_list_refs: Vec::new(),
            attribute_list_size: 0,
            attribute_list_runs: Vec::new(),
            attribute_list_broken: false,
        });
    }
    let first_attr = read_u16(record, 0x14)? as usize;
    let used_size = read_u32(record, 0x18)? as usize;
    let limit = if used_size >= first_attr && used_size <= record.len() {
        used_size
    } else {
        record.len()
    };
    if first_attr < 0x18 || first_attr > limit {
        return None;
    }

    let mut names = Vec::new();
    let mut data_extents: Vec<DataExtent> = Vec::new();
    let mut data_list_refs: Vec<(u64, u64)> = Vec::new();
    let mut attribute_list_size = 0u64;
    let mut attribute_list_runs = Vec::new();
    let mut attribute_list_broken = false;
    let mut is_reparse = false;
    let mut offset = first_attr;
    while offset + 8 <= limit {
        let attr_type = read_u32(record, offset)?;
        if attr_type == ATTR_END {
            break;
        }
        let attr_len = read_u32(record, offset + 4)? as usize;
        if attr_len < 16 || attr_len > limit - offset {
            break;
        }
        let attr = &record[offset..offset + attr_len];
        let non_resident = attr[8] != 0;
        let name_len = attr[9];

        if attr_type == ATTR_FILE_NAME && !non_resident {
            if let Some(value) = resident_value(attr).filter(|value| value.len() >= 0x42) {
                if let (Some(parent_ref), Some(file_attrs)) =
                    (read_u64(value, 0), read_u32(value, 0x38))
                {
                    let name_length = value[0x40] as usize;
                    let namespace = value[0x41];
                    if name_length > 0 {
                        let bytes_len = name_length * 2;
                        if let Some(raw) = value.get(0x42..0x42 + bytes_len) {
                            let units: Vec<u16> = raw
                                .chunks_exact(2)
                                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                                .collect();
                            let name = String::from_utf16_lossy(&units);
                            if !name.is_empty() {
                                names.push(ParsedName {
                                    parent: parent_ref & FILE_REF_MASK,
                                    name,
                                    namespace,
                                });
                            }
                        }
                    }
                    if file_attrs & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                        is_reparse = true;
                    }
                }
            }
        } else if attr_type == ATTR_DATA && name_len == 0 {
            if !non_resident {
                if let Some(value) = resident_value(attr) {
                    data_extents.push(DataExtent {
                        lowest_vcn: 0,
                        real_size: value.len() as u64,
                        runs: Vec::new(),
                    });
                }
            } else if attr.len() >= 0x38 {
                if let Some(size) = read_u64(attr, 0x30) {
                    let lowest_vcn = read_u64(attr, 0x10).unwrap_or(0);
                    let mut runs = Vec::new();
                    if let Some(run_off) = read_u16(attr, 0x20).map(|value| value as usize) {
                        if run_off >= 0x38 && run_off < attr.len() {
                            runs = decode_runlist(&attr[run_off..]);
                        }
                    }
                    data_extents.push(DataExtent {
                        lowest_vcn,
                        real_size: size,
                        runs,
                    });
                }
            }
        } else if attr_type == ATTR_ATTRIBUTE_LIST {
            if let Some(value) = resident_value(attr) {
                match parse_attribute_list(value) {
                    Some(refs) => data_list_refs.extend(refs),
                    None => attribute_list_broken = true,
                }
            } else if attr.len() >= 0x38 {
                if let Some(size) = read_u64(attr, 0x30) {
                    let mut runs = Vec::new();
                    if let Some(run_off) = read_u16(attr, 0x20).map(|value| value as usize) {
                        if run_off >= 0x38 && run_off < attr.len() {
                            runs = decode_runlist(&attr[run_off..]);
                        }
                    }
                    attribute_list_size = size;
                    attribute_list_runs = runs;
                    if attribute_list_size == 0 || attribute_list_runs.is_empty() {
                        attribute_list_broken = true;
                    }
                } else {
                    attribute_list_broken = true;
                }
            } else {
                attribute_list_broken = true;
            }
        } else if attr_type == ATTR_REPARSE_POINT {
            is_reparse = true;
        } else if attr_type == ATTR_STANDARD_INFORMATION && !non_resident {
            if let Some(file_attrs) = resident_value(attr)
                .filter(|value| value.len() >= 0x24)
                .and_then(|value| read_u32(value, 0x20))
            {
                if file_attrs & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                    is_reparse = true;
                }
            }
        }
        offset += attr_len;
    }

    let data_size = data_extents
        .iter()
        .find(|extent| extent.lowest_vcn == 0)
        .map(|extent| extent.real_size)
        .unwrap_or(0);
    Some(ParsedRecord {
        in_use,
        is_dir,
        is_reparse,
        base_record,
        names,
        data_size,
        data_extents,
        data_list_refs,
        attribute_list_size,
        attribute_list_runs,
        attribute_list_broken,
    })
}

/// Concatenate the data runs of every extent of the unnamed `$DATA` stream in
/// virtual-cluster order. Each extent's runlist starts at LCN 0 again.
fn ordered_runs(extents: &[DataExtent]) -> Vec<DataRun> {
    let mut ordered: Vec<&DataExtent> = extents.iter().collect();
    ordered.sort_by_key(|extent| extent.lowest_vcn);
    ordered
        .into_iter()
        .flat_map(|extent| extent.runs.iter().copied())
        .collect()
}

/// Resolve unnamed `$DATA` sizes and extents that live in attribute-list
/// extension records. Returns false when a file's data could not be resolved,
/// so the caller can fall back to a normal folder walk instead of undercounting.
fn resolve_data_extents(
    records: &mut [(u64, ParsedRecord)],
    extensions: &HashMap<u64, ParsedRecord>,
) -> bool {
    let mut extension_data: HashMap<u64, Vec<(u64, u64)>> = HashMap::new();
    for extension in extensions.values() {
        if extension.base_record == 0 {
            continue;
        }
        for extent in &extension.data_extents {
            let extents = extension_data.entry(extension.base_record).or_default();
            if !extents
                .iter()
                .any(|(lowest_vcn, _)| *lowest_vcn == extent.lowest_vcn)
            {
                extents.push((extent.lowest_vcn, extent.real_size));
            }
        }
    }
    let mut unresolved = false;
    for (record_number, record) in records.iter_mut() {
        if !record.usable() {
            continue;
        }
        let refs = std::mem::take(&mut record.data_list_refs);
        let mut missing_refs: Vec<u64> = Vec::new();
        for (lowest_vcn, extension_record) in refs {
            if record
                .data_extents
                .iter()
                .any(|extent| extent.lowest_vcn == lowest_vcn)
            {
                continue;
            }
            let extent = extensions
                .get(&extension_record)
                .and_then(|extension| {
                    extension
                        .data_extents
                        .iter()
                        .find(|extent| extent.lowest_vcn == lowest_vcn)
                })
                .map(|extent| DataExtent {
                    lowest_vcn: extent.lowest_vcn,
                    real_size: extent.real_size,
                    runs: Vec::new(),
                });
            if let Some(extent) = extent {
                record.data_extents.push(extent);
            } else {
                missing_refs.push(lowest_vcn);
            }
        }
        // Extension records point back to their base record, so this also
        // resolves files whose attribute list itself is non-resident.
        if let Some(extents) = extension_data.get(record_number) {
            for (lowest_vcn, real_size) in extents {
                if !record
                    .data_extents
                    .iter()
                    .any(|extent| extent.lowest_vcn == *lowest_vcn)
                {
                    record.data_extents.push(DataExtent {
                        lowest_vcn: *lowest_vcn,
                        real_size: *real_size,
                        runs: Vec::new(),
                    });
                }
            }
        }
        if record.attribute_list_broken
            || missing_refs.iter().any(|lowest_vcn| {
                !record
                    .data_extents
                    .iter()
                    .any(|extent| extent.lowest_vcn == *lowest_vcn)
            })
        {
            unresolved = true;
        }
        if let Some(first) = record
            .data_extents
            .iter()
            .find(|extent| extent.lowest_vcn == 0)
        {
            record.data_size = first.real_size;
        }
    }
    !unresolved
}

fn is_root_metadata(name: &str) -> bool {
    ROOT_METADATA_NAMES
        .iter()
        .any(|metadata| metadata.eq_ignore_ascii_case(name))
}

fn root_display_name(root: &Path) -> String {
    root.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| root.to_string_lossy().into_owned())
}

#[derive(Clone, Debug)]
struct Link {
    parent: u64,
    record: u64,
    name: String,
}

#[derive(Clone, Copy, Debug)]
struct RecordMeta {
    is_dir: bool,
    size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RankedFile {
    size: u64,
    path: PathBuf,
}

impl PartialOrd for RankedFile {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for RankedFile {
    fn cmp(&self, other: &Self) -> Ordering {
        // The max-heap keeps the worst candidate on top: smaller size, and for
        // equal sizes the path that sorts later.
        other
            .size
            .cmp(&self.size)
            .then_with(|| self.path.cmp(&other.path))
    }
}

struct TopState {
    heap: BinaryHeap<RankedFile>,
    max_files: usize,
    node_count: usize,
    skipped: u64,
}

impl TopState {
    fn consider(&mut self, path: PathBuf, size: u64) {
        if self.max_files == 0 {
            return;
        }
        let better_than_worst = match self.heap.peek() {
            Some(worst) => {
                size > worst.size || (size == worst.size && path < worst.path)
            }
            None => true,
        };
        if self.heap.len() < self.max_files {
            self.heap.push(RankedFile { size, path });
        } else if better_than_worst {
            self.heap.pop();
            self.heap.push(RankedFile { size, path });
        }
    }
}

struct BuiltTree {
    root: UsageNode,
    top_files: Vec<FileEntry>,
    total_bytes: u64,
    total_files: u64,
    skipped: u64,
    root_found: bool,
}

/// Build the folder tree for a volume. Each folder keeps its direct file
/// names and sizes for nested map chunks; full file paths are built only for
/// the top-files heap when `max_files > 0`.
fn build_usage_tree(
    root_path: &Path,
    records: Vec<(u64, ParsedRecord)>,
    max_files: usize,
) -> BuiltTree {
    let mut meta: HashMap<u64, RecordMeta> = HashMap::new();
    let mut links: Vec<Link> = Vec::new();
    for (number, mut record) in records {
        if !record.usable() {
            continue;
        }
        meta.insert(
            number,
            RecordMeta {
                is_dir: record.is_dir,
                size: record.data_size,
            },
        );
        if number == ROOT_RECORD {
            continue;
        }
        let has_non_dos = record
            .names
            .iter()
            .any(|name| name.namespace != NS_DOS);
        for name in record.names.drain(..) {
            if has_non_dos && name.namespace == NS_DOS {
                continue;
            }
            if name.name.is_empty() {
                continue;
            }
            if name.parent == ROOT_RECORD && is_root_metadata(&name.name) {
                continue;
            }
            links.push(Link {
                parent: name.parent,
                record: number,
                name: name.name,
            });
        }
    }
    links.sort_by(|a, b| {
        a.parent
            .cmp(&b.parent)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.record.cmp(&b.record))
    });
    links.dedup_by(|a, b| a.parent == b.parent && a.record == b.record && a.name == b.name);

    let root_found = meta
        .get(&ROOT_RECORD)
        .is_some_and(|record| record.is_dir);
    let mut root = UsageNode {
        path: root_path.to_path_buf(),
        name: root_display_name(root_path),
        size: 0,
        files: 0,
        children: Vec::new(),
        file_entries: Vec::new(),
        removed: false,
        deleted: false,
        deleted_files: 0,
    };
    let mut state = TopState {
        heap: BinaryHeap::new(),
        max_files,
        node_count: 1,
        skipped: 0,
    };
    if root_found {
        let mut ancestors = Vec::new();
        fill_folder(
            &mut root,
            ROOT_RECORD,
            root_path,
            0,
            &mut ancestors,
            &meta,
            &links,
            &mut state,
        );
    }
    let mut top_files: Vec<FileEntry> = state
        .heap
        .into_vec()
        .into_iter()
        .map(|ranked| FileEntry {
            path: ranked.path,
            size: ranked.size,
            modified: None,
        })
        .collect();
    top_files.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.path.cmp(&b.path)));
    BuiltTree {
        total_bytes: root.size,
        total_files: root.files,
        root,
        top_files,
        skipped: state.skipped,
        root_found,
    }
}

#[allow(clippy::too_many_arguments)]
fn fill_folder(
    node: &mut UsageNode,
    record_number: u64,
    dir_path: &Path,
    depth: usize,
    ancestors: &mut Vec<u64>,
    meta: &HashMap<u64, RecordMeta>,
    links: &[Link],
    state: &mut TopState,
) {
    if depth > MAX_DEPTH {
        state.skipped = state.skipped.saturating_add(1);
        return;
    }
    let start = links.partition_point(|link| link.parent < record_number);
    ancestors.push(record_number);
    let mut child_nodes = Vec::new();
    let mut index = start;
    while index < links.len() && links[index].parent == record_number {
        let link = &links[index];
        index += 1;
        let Some(record_meta) = meta.get(&link.record) else {
            continue;
        };
        if ancestors.contains(&link.record) {
            state.skipped = state.skipped.saturating_add(1);
            continue;
        }
        if record_meta.is_dir {
            if state.node_count >= MAX_NODES {
                state.skipped = state.skipped.saturating_add(1);
                continue;
            }
            state.node_count += 1;
            let child_path = dir_path.join(&link.name);
            let mut child = UsageNode {
                path: child_path.clone(),
                name: link.name.clone(),
                size: 0,
                files: 0,
                children: Vec::new(),
                file_entries: Vec::new(),
                removed: false,
                deleted: false,
                deleted_files: 0,
            };
            fill_folder(
                &mut child,
                link.record,
                &child_path,
                depth + 1,
                ancestors,
                meta,
                links,
                state,
            );
            node.size = node.size.saturating_add(child.size);
            node.files = node.files.saturating_add(child.files);
            child_nodes.push(child);
        } else {
            node.size = node.size.saturating_add(record_meta.size);
            node.files = node.files.saturating_add(1);
            // Direct file leaves keep only the name and size for map chunks.
            // Full paths are built only when the top-files heap is requested.
            node.file_entries.push(UsageFile {
                name: link.name.clone(),
                size: record_meta.size,
                deleted: false,
            });
            if state.max_files > 0 {
                state.consider(dir_path.join(&link.name), record_meta.size);
            }
        }
    }
    ancestors.pop();
    child_nodes.sort_by(|a, b| {
        b.size
            .cmp(&a.size)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    node.file_entries.sort_by(|a, b| {
        b.size
            .cmp(&a.size)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    node.children = child_nodes;
}

#[cfg(windows)]
mod volume {
    use super::*;

    use std::fs::File;
    use std::io::{Error, ErrorKind};
    use std::mem::size_of;
    use std::os::windows::fs::FileExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle};

    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{GENERIC_READ, HANDLE};
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, GetDriveTypeW, GetVolumeInformationW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_DELETE,
        FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows::Win32::System::IO::DeviceIoControl;

    const FSCTL_GET_NTFS_VOLUME_DATA: u32 = 0x0009_0064;
    const DRIVE_FIXED: u32 = 3;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    #[allow(dead_code)]
    struct NtfsVolumeData {
        volume_serial_number: i64,
        number_sectors: i64,
        total_clusters: i64,
        free_clusters: i64,
        total_reserved: i64,
        bytes_per_sector: u32,
        bytes_per_cluster: u32,
        bytes_per_file_record_segment: u32,
        clusters_per_file_record_segment: u32,
        mft_valid_data_length: i64,
        mft_start_lcn: i64,
        mft2_start_lcn: i64,
        mft_zone_start: i64,
        mft_zone_end: i64,
    }

    pub(super) fn is_ntfs_drive_root(root: &Path) -> bool {
        let Some(letter) = drive_letter(root) else {
            return false;
        };
        let root_path = format!("{letter}:\\");
        let wide: Vec<u16> = root_path.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: `wide` is a null-terminated UTF-16 path that outlives the call.
        let drive_type = unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) };
        if drive_type != DRIVE_FIXED {
            return false;
        }
        let mut filesystem = [0u16; 32];
        // SAFETY: `wide` is a valid null-terminated root path and `filesystem`
        // is a writable buffer that outlives the call.
        let result = unsafe {
            GetVolumeInformationW(
                PCWSTR(wide.as_ptr()),
                None,
                None,
                None,
                None,
                Some(&mut filesystem),
            )
        };
        if result.is_err() {
            return false;
        }
        let length = filesystem
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(filesystem.len());
        String::from_utf16_lossy(&filesystem[..length]).eq_ignore_ascii_case("NTFS")
    }

    fn open_volume(letter: char) -> Result<File, String> {
        let path = format!(r"\\.\{letter}:");
        let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: `wide` is a null-terminated UTF-16 device path that outlives
        // the call. The handle is read-only and is moved into the returned
        // `File`, which closes it on drop.
        let handle = unsafe {
            CreateFileW(
                PCWSTR(wide.as_ptr()),
                GENERIC_READ.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            )
        }
        .map_err(|error| {
            format!(
                "Windows could not open drive {letter}: for reading: {}.",
                error.message()
            )
        })?;
        // SAFETY: `handle` is a valid handle from CreateFileW and ownership
        // moves to this File; nothing else closes it.
        let file = unsafe { File::from_raw_handle(handle.0) };
        Ok(file)
    }

    fn ntfs_volume_data(file: &File) -> Result<NtfsVolumeData, String> {
        let mut data = NtfsVolumeData::default();
        let mut returned = 0u32;
        // SAFETY: `file` owns an open volume handle for the duration of the
        // call; `data` is a valid writable buffer of the size passed, and
        // `returned` is a valid out pointer. Pointers are not kept.
        let result = unsafe {
            DeviceIoControl(
                HANDLE(file.as_raw_handle()),
                FSCTL_GET_NTFS_VOLUME_DATA,
                None,
                0,
                Some((&mut data as *mut NtfsVolumeData).cast()),
                size_of::<NtfsVolumeData>() as u32,
                Some(&mut returned),
                None,
            )
        };
        if let Err(error) = result {
            return Err(format!(
                "Windows could not read the NTFS volume layout: {}.",
                error.message()
            ));
        }
        if (returned as usize) < size_of::<NtfsVolumeData>() {
            return Err("Windows returned an incomplete NTFS volume layout.".to_string());
        }
        Ok(data)
    }

    fn read_at(file: &File, offset: u64, buffer: &mut [u8]) -> std::io::Result<()> {
        let mut done = 0usize;
        while done < buffer.len() {
            let Some(position) = offset.checked_add(done as u64) else {
                return Err(Error::new(
                    ErrorKind::InvalidInput,
                    "The volume offset is too large.",
                ));
            };
            match file.seek_read(&mut buffer[done..], position) {
                Ok(0) => {
                    return Err(Error::new(
                        ErrorKind::UnexpectedEof,
                        "The volume ended before the MFT did.",
                    ));
                }
                Ok(read) => done += read,
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    #[derive(Clone, Copy)]
    struct StreamRun {
        offset: Option<u64>,
        length: u64,
    }

    struct StreamReader<'a> {
        file: &'a File,
        runs: Vec<StreamRun>,
        run_index: usize,
        run_offset: u64,
        total: u64,
        cancel: &'a AtomicBool,
    }

    impl<'a> StreamReader<'a> {
        fn new(
            file: &'a File,
            data_runs: &[DataRun],
            cluster_size: u64,
            cancel: &'a AtomicBool,
        ) -> Result<Self, String> {
            let mut runs = Vec::new();
            let mut total = 0u64;
            for run in data_runs {
                if run.clusters == 0 {
                    continue;
                }
                let length = run
                    .clusters
                    .checked_mul(cluster_size)
                    .ok_or_else(|| "The MFT is too large to map.".to_string())?;
                let offset = if run.sparse {
                    None
                } else {
                    if run.lcn < 0 {
                        return Err("The MFT data runs are invalid.".to_string());
                    }
                    let base = (run.lcn as u64)
                        .checked_mul(cluster_size)
                        .ok_or_else(|| "The MFT offset is too large to map.".to_string())?;
                    Some(base)
                };
                total = total
                    .checked_add(length)
                    .ok_or_else(|| "The MFT is too large to map.".to_string())?;
                runs.push(StreamRun { offset, length });
            }
            if runs.is_empty() {
                return Err("The MFT has no data runs.".to_string());
            }
            Ok(Self {
                file,
                runs,
                run_index: 0,
                run_offset: 0,
                total,
                cancel,
            })
        }

        fn read_up_to(&mut self, out: &mut [u8]) -> Result<usize, String> {
            let mut written = 0usize;
            while written < out.len() && self.run_index < self.runs.len() {
                if self.cancel.load(AtomicOrdering::Relaxed) {
                    break;
                }
                let run = self.runs[self.run_index];
                if self.run_offset >= run.length {
                    self.run_index += 1;
                    self.run_offset = 0;
                    continue;
                }
                let remaining = run.length - self.run_offset;
                let take = ((out.len() - written) as u64).min(remaining) as usize;
                match run.offset {
                    Some(base) => {
                        let offset = base.checked_add(self.run_offset).ok_or_else(|| {
                            "The MFT offset is too large to map.".to_string()
                        })?;
                        read_at(self.file, offset, &mut out[written..written + take])
                            .map_err(|error| {
                                format!("Windows could not read the MFT: {error}.")
                            })?;
                    }
                    None => out[written..written + take].fill(0),
                }
                written += take;
                self.run_offset += take as u64;
                if self.run_offset >= run.length {
                    self.run_index += 1;
                    self.run_offset = 0;
                }
            }
            Ok(written)
        }
    }

    /// Read `$ATTRIBUTE_LIST` streams that do not fit in their base record.
    /// Their entries tell which extension records hold the unnamed `$DATA`
    /// extents. A failed read marks the record broken so the scan falls back
    /// instead of undercounting the file.
    fn read_nonresident_attribute_lists(
        file: &File,
        sector_size: usize,
        cluster_size: u64,
        records: &mut [(u64, ParsedRecord)],
        cancel: &AtomicBool,
    ) {
        const MAX_ATTRIBUTE_LIST_BYTES: u64 = 16 * 1024 * 1024;
        for (_, record) in records.iter_mut() {
            if record.attribute_list_runs.is_empty() || record.attribute_list_broken {
                continue;
            }
            if cancel.load(AtomicOrdering::Relaxed) {
                break;
            }
            let size = record.attribute_list_size;
            if size == 0 || size > MAX_ATTRIBUTE_LIST_BYTES {
                record.attribute_list_broken = true;
                continue;
            }
            // Volume handles require reads of whole sectors.
            let want = size
                .checked_add(sector_size as u64 - 1)
                .map(|value| value / sector_size as u64 * sector_size as u64)
                .unwrap_or(0);
            if want == 0 {
                record.attribute_list_broken = true;
                continue;
            }
            let Ok(mut reader) =
                StreamReader::new(file, &record.attribute_list_runs, cluster_size, cancel)
            else {
                record.attribute_list_broken = true;
                continue;
            };
            if reader.total < want {
                record.attribute_list_broken = true;
                continue;
            }
            let mut bytes = vec![0u8; want as usize];
            let Ok(got) = reader.read_up_to(&mut bytes) else {
                record.attribute_list_broken = true;
                continue;
            };
            if cancel.load(AtomicOrdering::Relaxed) {
                break;
            }
            if got < bytes.len() {
                record.attribute_list_broken = true;
                continue;
            }
            let Some(refs) = parse_attribute_list(&bytes[..size as usize]) else {
                record.attribute_list_broken = true;
                continue;
            };
            record.data_list_refs.extend(refs);
            record.attribute_list_runs.clear();
        }
    }

    pub(super) fn scan_drive_windows(
        root: &Path,
        letter: char,
        max_files: usize,
        cancel: &AtomicBool,
    ) -> Result<MftScan, String> {
        let file = open_volume(letter)?;
        let info = ntfs_volume_data(&file)?;
        let sector_size = info.bytes_per_sector as usize;
        let cluster_size = info.bytes_per_cluster as u64;
        let record_size = info.bytes_per_file_record_segment as usize;
        if !(512..=4096).contains(&sector_size) || !sector_size.is_power_of_two() {
            return Err("The NTFS sector size is not supported.".to_string());
        }
        if cluster_size == 0 || record_size < 512 || record_size % sector_size != 0 {
            return Err("The NTFS record layout is not supported.".to_string());
        }
        if record_size > 64 * 1024 {
            return Err("The NTFS record size is not supported.".to_string());
        }
        if info.mft_start_lcn < 0 {
            return Err("The MFT start location is invalid.".to_string());
        }
        let mft_offset = (info.mft_start_lcn as u64)
            .checked_mul(cluster_size)
            .ok_or_else(|| "The MFT start offset is too large.".to_string())?;

        let mut first = vec![0u8; record_size];
        read_at(&file, mft_offset, &mut first)
            .map_err(|error| format!("Windows could not read the MFT: {error}."))?;
        let first_record = parse_record(&mut first, sector_size)
            .ok_or_else(|| "The MFT record layout could not be read.".to_string())?;
        let data_runs = ordered_runs(&first_record.data_extents);
        if data_runs.is_empty() {
            return Err("The MFT data runs could not be read.".to_string());
        }
        let covered = data_runs
            .iter()
            .filter(|run| !run.sparse)
            .filter_map(|run| run.clusters.checked_mul(cluster_size))
            .fold(0u64, u64::saturating_add);
        if covered < first_record.data_size {
            return Err("The MFT data runs were incomplete.".to_string());
        }
        let mut reader = StreamReader::new(&file, &data_runs, cluster_size, cancel)?;
        let valid = if info.mft_valid_data_length > 0 {
            (info.mft_valid_data_length as u64).min(reader.total)
        } else {
            reader.total
        };
        let record_size_u64 = record_size as u64;
        let total_limit = (valid / record_size_u64) * record_size_u64;
        let records_per_chunk = (CHUNK_BYTES / record_size).max(1);
        let chunk_capacity = records_per_chunk * record_size;
        let mut chunk = vec![0u8; chunk_capacity];
        let mut records: Vec<(u64, ParsedRecord)> = Vec::new();
        let mut extensions: HashMap<u64, ParsedRecord> = HashMap::new();
        let mut next_number = 0u64;
        let mut processed = 0u64;
        let mut cancelled = false;

        while processed < total_limit {
            if cancel.load(AtomicOrdering::Relaxed) {
                cancelled = true;
                break;
            }
            let remaining = total_limit - processed;
            let want = ((chunk_capacity as u64).min(remaining) as usize / record_size) * record_size;
            if want < record_size {
                break;
            }
            let got = reader.read_up_to(&mut chunk[..want])?;
            let count = got / record_size;
            if count == 0 {
                break;
            }
            for index in 0..count {
                let slot = next_number + index as u64;
                let bytes = &mut chunk[index * record_size..(index + 1) * record_size];
                if let Some(mut parsed) = parse_record(bytes, sector_size) {
                    if slot != 0 {
                        // Only record 0 needs its data runs; drop the rest so a
                        // whole drive with millions of files stays small.
                        for extent in &mut parsed.data_extents {
                            extent.runs.clear();
                        }
                        if parsed.base_record != 0 {
                            if !parsed.data_extents.is_empty() {
                                extensions.insert(slot, parsed);
                            }
                        } else if parsed.usable() {
                            records.push((slot, parsed));
                        }
                    }
                }
            }
            next_number += count as u64;
            processed += (count * record_size) as u64;
            if got < want {
                break;
            }
        }
        if cancel.load(AtomicOrdering::Relaxed) {
            cancelled = true;
        }
        read_nonresident_attribute_lists(
            &file,
            sector_size,
            cluster_size,
            &mut records,
            cancel,
        );
        if !resolve_data_extents(&mut records, &extensions) {
            return Err(
                "A file on this drive uses an attribute list that could not be read.".to_string(),
            );
        }

        let built = build_usage_tree(root, records, max_files);
        if !built.root_found {
            return Err("The MFT root folder could not be read.".to_string());
        }
        Ok(MftScan {
            usage: UsageScan {
                roots: vec![built.root],
                total_bytes: built.total_bytes,
                total_files: built.total_files,
                skipped: built.skipped,
                cancelled,
                mft: true,
            },
            top_files: built.top_files,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_SECTOR: usize = 512;
    const TEST_RECORD: usize = 1024;

    fn put_u16(buffer: &mut [u8], offset: usize, value: u16) {
        buffer[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
    }

    fn put_u32(buffer: &mut [u8], offset: usize, value: u32) {
        buffer[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn put_u64(buffer: &mut [u8], offset: usize, value: u64) {
        buffer[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }

    fn push_file_name(
        record: &mut [u8],
        offset: usize,
        parent: u64,
        name: &str,
        namespace: u8,
        file_attrs: u32,
    ) -> usize {
        let units: Vec<u16> = name.encode_utf16().collect();
        let value_len = 0x42 + units.len() * 2;
        let attr_len = (0x18 + value_len + 7) & !7;
        put_u32(record, offset, ATTR_FILE_NAME);
        put_u32(record, offset + 4, attr_len as u32);
        record[offset + 8] = 0;
        record[offset + 9] = 0;
        put_u32(record, offset + 0x10, value_len as u32);
        put_u16(record, offset + 0x14, 0x18);
        let value = offset + 0x18;
        put_u64(record, value, parent);
        put_u32(record, value + 0x38, file_attrs);
        record[value + 0x40] = units.len() as u8;
        record[value + 0x41] = namespace;
        for (index, unit) in units.iter().enumerate() {
            put_u16(record, value + 0x42 + index * 2, *unit);
        }
        offset + attr_len
    }

    fn push_resident_data(record: &mut [u8], offset: usize, size: usize) -> usize {
        let attr_len = (0x18 + size + 7) & !7;
        put_u32(record, offset, ATTR_DATA);
        put_u32(record, offset + 4, attr_len as u32);
        record[offset + 8] = 0;
        record[offset + 9] = 0;
        put_u32(record, offset + 0x10, size as u32);
        put_u16(record, offset + 0x14, 0x18);
        offset + attr_len
    }

    fn push_nonresident_data(record: &mut [u8], offset: usize, size: u64, runs: &[u8]) -> usize {
        let attr_len = (0x38 + runs.len() + 7) & !7;
        put_u32(record, offset, ATTR_DATA);
        put_u32(record, offset + 4, attr_len as u32);
        record[offset + 8] = 1;
        record[offset + 9] = 0;
        put_u16(record, offset + 0x20, 0x38);
        put_u64(record, offset + 0x30, size);
        record[offset + 0x38..offset + 0x38 + runs.len()].copy_from_slice(runs);
        offset + attr_len
    }

    fn push_attribute_list(
        record: &mut [u8],
        offset: usize,
        entries: &[(u32, u8, u64, u64)],
    ) -> usize {
        let value_len = entries.len() * 0x20;
        let attr_len = (0x18 + value_len + 7) & !7;
        put_u32(record, offset, ATTR_ATTRIBUTE_LIST);
        put_u32(record, offset + 4, attr_len as u32);
        record[offset + 8] = 0;
        record[offset + 9] = 0;
        put_u32(record, offset + 0x10, value_len as u32);
        put_u16(record, offset + 0x14, 0x18);
        for (index, (attr_type, name_len, lowest_vcn, file_ref)) in entries.iter().enumerate() {
            let entry = offset + 0x18 + index * 0x20;
            put_u32(record, entry, *attr_type);
            put_u32(record, entry + 4, 0x20);
            record[entry + 6] = *name_len;
            record[entry + 7] = 0x1A;
            put_u64(record, entry + 8, *lowest_vcn);
            put_u64(record, entry + 0x10, *file_ref);
            put_u16(record, entry + 0x18, 0);
        }
        offset + attr_len
    }

    fn record_with_attribute_list(
        names: &[(u64, &str, u8)],
        entries: &[(u32, u8, u64, u64)],
    ) -> Vec<u8> {
        let mut record = test_record(FLAG_IN_USE, names, None, 0);
        let used = read_u32(&record, 0x18).unwrap() as usize;
        let end = used - 4;
        let mut offset = push_attribute_list(&mut record, end, entries);
        put_u32(&mut record, offset, ATTR_END);
        offset += 4;
        put_u32(&mut record, 0x18, offset as u32);
        record
    }

    fn push_nonresident_attribute_list(
        record: &mut [u8],
        offset: usize,
        size: u64,
        runs: &[u8],
    ) -> usize {
        let attr_len = (0x38 + runs.len() + 7) & !7;
        put_u32(record, offset, ATTR_ATTRIBUTE_LIST);
        put_u32(record, offset + 4, attr_len as u32);
        record[offset + 8] = 1;
        record[offset + 9] = 0;
        put_u16(record, offset + 0x20, 0x38);
        put_u64(record, offset + 0x30, size);
        record[offset + 0x38..offset + 0x38 + runs.len()].copy_from_slice(runs);
        offset + attr_len
    }

    fn record_with_nonresident_attribute_list(
        names: &[(u64, &str, u8)],
        size: u64,
        runs: &[u8],
    ) -> Vec<u8> {
        let mut record = test_record(FLAG_IN_USE, names, None, 0);
        let used = read_u32(&record, 0x18).unwrap() as usize;
        let end = used - 4;
        let mut offset = push_nonresident_attribute_list(&mut record, end, size, runs);
        put_u32(&mut record, offset, ATTR_END);
        offset += 4;
        put_u32(&mut record, 0x18, offset as u32);
        record
    }

    enum TestData {
        Resident(usize),
        NonResident(u64, Vec<u8>),
    }

    fn test_record(
        flags: u16,
        names: &[(u64, &str, u8)],
        data: Option<TestData>,
        file_attrs: u32,
    ) -> Vec<u8> {
        let mut record = vec![0u8; TEST_RECORD];
        record[0..4].copy_from_slice(&RECORD_MAGIC);
        put_u16(&mut record, 0x04, 0x30);
        put_u16(&mut record, 0x06, 3);
        put_u16(&mut record, 0x14, 0x38);
        put_u16(&mut record, 0x16, flags);
        let mut offset = 0x38usize;
        for (parent, name, namespace) in names {
            offset = push_file_name(&mut record, offset, *parent, name, *namespace, file_attrs);
        }
        if let Some(data) = data {
            offset = match data {
                TestData::Resident(size) => push_resident_data(&mut record, offset, size),
                TestData::NonResident(size, runs) => {
                    push_nonresident_data(&mut record, offset, size, &runs)
                }
            };
        }
        put_u32(&mut record, offset, ATTR_END);
        offset += 4;
        put_u32(&mut record, 0x18, offset as u32);
        put_u32(&mut record, 0x1C, TEST_RECORD as u32);
        let usn = 0x000Au16;
        put_u16(&mut record, 0x30, usn);
        put_u16(&mut record, 0x32, 0x1122);
        put_u16(&mut record, 0x34, 0x3344);
        put_u16(&mut record, TEST_SECTOR - 2, usn);
        put_u16(&mut record, TEST_RECORD - 2, usn);
        assert!(offset < 500, "synthetic record attributes overflowed");
        record
    }

    fn parse_ok(
        number: u64,
        flags: u16,
        names: &[(u64, &str, u8)],
        data: Option<TestData>,
        file_attrs: u32,
    ) -> (u64, ParsedRecord) {
        let mut bytes = test_record(
            flags | FLAG_IN_USE,
            names,
            data,
            file_attrs,
        );
        let parsed = parse_record(&mut bytes, TEST_SECTOR).expect("parse synthetic record");
        (number, parsed)
    }

    fn file_record(number: u64, parent: u64, name: &str, size: u64) -> (u64, ParsedRecord) {
        let data = if size > 500 {
            TestData::NonResident(size, vec![0x11, 0x04, 0x20, 0x00])
        } else {
            TestData::Resident(size as usize)
        };
        parse_ok(number, 0, &[(parent, name, 1)], Some(data), 0)
    }

    fn folder_record(number: u64, parent: u64, name: &str) -> (u64, ParsedRecord) {
        parse_ok(
            number,
            FLAG_DIRECTORY,
            &[(parent, name, 1)],
            None,
            0,
        )
    }

    #[test]
    fn fixups_restore_sector_tails_and_reject_bad_sequence() {
        let mut record = test_record(FLAG_IN_USE, &[(5, ".", 1)], None, 0);
        assert_eq!(&record[TEST_SECTOR - 2..TEST_SECTOR], &[0x0A, 0x00]);
        assert_eq!(&record[TEST_RECORD - 2..], &[0x0A, 0x00]);
        assert!(apply_fixups(&mut record, TEST_SECTOR));
        assert_eq!(&record[TEST_SECTOR - 2..TEST_SECTOR], &[0x22, 0x11]);
        assert_eq!(&record[TEST_RECORD - 2..], &[0x44, 0x33]);

        let mut corrupt = test_record(FLAG_IN_USE, &[(5, ".", 1)], None, 0);
        corrupt[TEST_RECORD - 1] ^= 0xFF;
        assert_eq!(parse_record(&mut corrupt, TEST_SECTOR), None);
    }

    #[test]
    fn parses_file_names_and_data_sizes() {
        let mut record = test_record(
            FLAG_IN_USE,
            &[(5, "alpha.txt", 1)],
            Some(TestData::Resident(42)),
            0,
        );
        let parsed = parse_record(&mut record, TEST_SECTOR).expect("parse resident file");
        assert!(parsed.usable());
        assert!(!parsed.is_dir);
        assert_eq!(parsed.data_size, 42);
        assert_eq!(parsed.names.len(), 1);
        assert_eq!(parsed.names[0].parent, 5);
        assert_eq!(parsed.names[0].name, "alpha.txt");
        assert_eq!(parsed.names[0].namespace, 1);

        let mut big = test_record(
            FLAG_IN_USE,
            &[(10, "beta.bin", 3)],
            Some(TestData::NonResident(5_000_000, vec![0x11, 0x04, 0x20, 0x00])),
            0,
        );
        let parsed = parse_record(&mut big, TEST_SECTOR).expect("parse non-resident file");
        assert_eq!(parsed.data_size, 5_000_000);
        assert_eq!(
            parsed.data_extents,
            vec![DataExtent {
                lowest_vcn: 0,
                real_size: 5_000_000,
                runs: vec![DataRun {
                    lcn: 0x20,
                    clusters: 4,
                    sparse: false,
                }],
            }]
        );

        let mut folder = test_record(
            FLAG_IN_USE | FLAG_DIRECTORY,
            &[(5, "folder", 1)],
            None,
            0,
        );
        let parsed = parse_record(&mut folder, TEST_SECTOR).expect("parse folder");
        assert!(parsed.is_dir);
        assert_eq!(parsed.data_size, 0);

        let mut reparse = test_record(
            FLAG_IN_USE,
            &[(5, "link", 1)],
            None,
            FILE_ATTRIBUTE_REPARSE_POINT,
        );
        let parsed = parse_record(&mut reparse, TEST_SECTOR).expect("parse reparse point");
        assert!(parsed.is_reparse);
        assert!(!parsed.usable());
    }

    #[test]
    fn resolves_data_size_from_attribute_list_extension_record() {
        let mut base =
            record_with_attribute_list(&[(5, "archive.bin", 1)], &[(ATTR_DATA, 0, 0, 40)]);
        let parsed = parse_record(&mut base, TEST_SECTOR).expect("parse base record");
        assert!(parsed.usable());
        assert_eq!(parsed.data_size, 0);
        assert_eq!(parsed.data_list_refs, vec![(0, 40)]);
        assert!(!parsed.attribute_list_broken);
        assert_eq!(parsed.attribute_list_size, 0);

        let mut ext = test_record(
            FLAG_IN_USE,
            &[],
            Some(TestData::NonResident(
                9_000,
                vec![0x11, 0x04, 0x20, 0x00],
            )),
            0,
        );
        put_u64(&mut ext, 0x20, 30);
        let mut parsed_ext = parse_record(&mut ext, TEST_SECTOR).expect("parse extension");
        assert_eq!(parsed_ext.base_record, 30);
        assert!(!parsed_ext.usable());
        for extent in &mut parsed_ext.data_extents {
            extent.runs.clear();
        }
        let mut extensions = HashMap::new();
        extensions.insert(40u64, parsed_ext);
        let mut records = vec![(30u64, parsed)];
        assert!(resolve_data_extents(&mut records, &extensions));
        assert_eq!(records[0].1.data_size, 9_000);
        assert_eq!(records[0].1.data_extents.len(), 1);
    }

    #[test]
    fn resolves_nonresident_attribute_list_data_from_extension_base_record() {
        let mut base_bytes = record_with_nonresident_attribute_list(
            &[(5, "linked.dll", 1)],
            64,
            &[0x11, 0x01, 0x05, 0x00],
        );
        let base = parse_record(&mut base_bytes, TEST_SECTOR).expect("parse base record");
        assert!(base.data_list_refs.is_empty());
        assert_eq!(base.attribute_list_size, 64);
        assert_eq!(
            base.attribute_list_runs,
            vec![DataRun {
                lcn: 5,
                clusters: 1,
                sparse: false,
            }]
        );
        assert!(!base.attribute_list_broken);
        let mut other_bytes = record_with_nonresident_attribute_list(
            &[(5, "other.dll", 1)],
            64,
            &[0x11, 0x01, 0x06, 0x00],
        );
        let other = parse_record(&mut other_bytes, TEST_SECTOR).expect("parse other record");
        let mut ext_bytes = test_record(
            FLAG_IN_USE,
            &[],
            Some(TestData::NonResident(
                1234,
                vec![0x11, 0x04, 0x20, 0x00],
            )),
            0,
        );
        put_u64(&mut ext_bytes, 0x20, 30);
        let mut extension = parse_record(&mut ext_bytes, TEST_SECTOR).expect("parse extension");
        assert_eq!(extension.base_record, 30);
        for extent in &mut extension.data_extents {
            extent.runs.clear();
        }
        let mut extensions = HashMap::new();
        extensions.insert(40u64, extension);
        let mut records = vec![(30u64, base), (31u64, other)];
        assert!(resolve_data_extents(&mut records, &extensions));
        assert_eq!(records[0].1.data_size, 1234);
        // The extension belongs only to record 30.
        assert_eq!(records[1].1.data_size, 0);
        assert!(records[1].1.data_extents.is_empty());
    }

    #[test]
    fn metadata_without_unnamed_data_does_not_force_fallback() {
        let mut bytes = record_with_nonresident_attribute_list(
            &[(5, "$Secure", 3)],
            64,
            &[0x11, 0x01, 0x05, 0x00],
        );
        let record = parse_record(&mut bytes, TEST_SECTOR).expect("parse metadata");
        assert!(record.data_list_refs.is_empty());
        assert!(!record.attribute_list_broken);
        let mut records = vec![(9u64, record)];
        assert!(resolve_data_extents(&mut records, &HashMap::new()));
        assert_eq!(records[0].1.data_size, 0);
    }

    #[test]
    fn broken_attribute_list_asks_for_fallback() {
        let mut bytes = record_with_nonresident_attribute_list(&[(5, "missing.dll", 1)], 64, &[]);
        let record = parse_record(&mut bytes, TEST_SECTOR).expect("parse broken list");
        assert!(record.attribute_list_broken);
        let mut records = vec![(30u64, record)];
        assert!(!resolve_data_extents(&mut records, &HashMap::new()));

        let mut bytes = record_with_nonresident_attribute_list(
            &[(5, "linked.dll", 1)],
            64,
            &[0x11, 0x01, 0x05, 0x00],
        );
        let mut record = parse_record(&mut bytes, TEST_SECTOR).expect("parse list record");
        // Simulate the list read: it names an extension record that is absent.
        record.data_list_refs.push((0, 40));
        let mut records = vec![(30u64, record)];
        assert!(!resolve_data_extents(&mut records, &HashMap::new()));
        assert!(parse_attribute_list(&[0u8; 10]).is_none());
        assert_eq!(parse_attribute_list(&[]), Some(Vec::new()));
    }

    #[test]
    fn missing_ref_uses_extension_base_record_when_available() {
        let mut base_bytes =
            record_with_attribute_list(&[(5, "linked.bin", 1)], &[(ATTR_DATA, 0, 0, 99)]);
        let base = parse_record(&mut base_bytes, TEST_SECTOR).expect("parse base record");
        let mut ext_bytes = test_record(
            FLAG_IN_USE,
            &[],
            Some(TestData::NonResident(
                555,
                vec![0x11, 0x04, 0x20, 0x00],
            )),
            0,
        );
        put_u64(&mut ext_bytes, 0x20, 30);
        let mut extension = parse_record(&mut ext_bytes, TEST_SECTOR).expect("parse extension");
        for extent in &mut extension.data_extents {
            extent.runs.clear();
        }
        let mut extensions = HashMap::new();
        extensions.insert(40u64, extension);
        let mut records = vec![(30u64, base)];
        assert!(resolve_data_extents(&mut records, &extensions));
        assert_eq!(records[0].1.data_size, 555);
    }

    #[test]
    fn unresolved_attribute_list_asks_for_fallback() {
        let mut base =
            record_with_attribute_list(&[(5, "archive.bin", 1)], &[(ATTR_DATA, 0, 0, 40)]);
        let parsed = parse_record(&mut base, TEST_SECTOR).expect("parse base record");
        let mut records = vec![(30u64, parsed)];
        assert!(!resolve_data_extents(&mut records, &HashMap::new()));

        let plain = parse_ok(
            10,
            0,
            &[(5, "normal.bin", 1)],
            Some(TestData::Resident(12)),
            0,
        );
        let mut records = vec![plain];
        assert!(resolve_data_extents(&mut records, &HashMap::new()));
        assert_eq!(records[0].1.data_size, 12);
    }

    #[test]
    fn orders_data_extent_runs_by_virtual_cluster() {
        let extents = vec![
            DataExtent {
                lowest_vcn: 4,
                real_size: 100,
                runs: vec![DataRun {
                    lcn: 200,
                    clusters: 2,
                    sparse: false,
                }],
            },
            DataExtent {
                lowest_vcn: 0,
                real_size: 100,
                runs: vec![DataRun {
                    lcn: 50,
                    clusters: 4,
                    sparse: false,
                }],
            },
        ];
        assert_eq!(
            ordered_runs(&extents),
            vec![
                DataRun {
                    lcn: 50,
                    clusters: 4,
                    sparse: false,
                },
                DataRun {
                    lcn: 200,
                    clusters: 2,
                    sparse: false,
                },
            ]
        );
    }

    #[test]
    fn ignores_malformed_records_without_panicking() {
        let mut bad_magic = test_record(FLAG_IN_USE, &[(5, "file", 1)], None, 0);
        bad_magic[0] = b'X';
        assert_eq!(parse_record(&mut bad_magic, TEST_SECTOR), None);
        assert_eq!(parse_record(&mut [0u8; 10], TEST_SECTOR), None);

        let mut truncated = test_record(FLAG_IN_USE, &[(5, "file", 1)], None, 0);
        put_u32(&mut truncated, 0x38 + 4, 0xFFFF);
        let parsed = parse_record(&mut truncated, TEST_SECTOR).expect("record still parses");
        assert!(parsed.names.is_empty());
        assert!(!parsed.usable());
    }

    #[test]
    fn decodes_runlist_with_positive_negative_and_sparse_runs() {
        let bytes = [
            0x11, 0x04, 0x10, // lcn 16, 4 clusters
            0x11, 0x02, 0xF0, // lcn 16 - 16 = 0, 2 clusters
            0x21, 0x05, 0x00, 0x01, // lcn 0 + 256 = 256, 5 clusters
            0x01, 0x03, // sparse run, 3 clusters
            0x11, 0x01, 0xFF, // lcn 256 - 1 = 255, 1 cluster
            0x00,
        ];
        let runs = decode_runlist(&bytes);
        assert_eq!(
            runs,
            vec![
                DataRun {
                    lcn: 16,
                    clusters: 4,
                    sparse: false,
                },
                DataRun {
                    lcn: 0,
                    clusters: 2,
                    sparse: false,
                },
                DataRun {
                    lcn: 256,
                    clusters: 5,
                    sparse: false,
                },
                DataRun {
                    lcn: 0,
                    clusters: 3,
                    sparse: true,
                },
                DataRun {
                    lcn: 255,
                    clusters: 1,
                    sparse: false,
                },
            ]
        );
        assert!(decode_runlist(&[0x11, 0x04]).is_empty());
        assert!(decode_runlist(&[0x00]).is_empty());
    }

    #[test]
    fn builds_tree_with_nested_folders_and_filters_links() {
        let root = Path::new("mft-root");
        let mut records = vec![
            parse_ok(5, FLAG_DIRECTORY, &[(5, ".", 3)], None, 0),
            folder_record(10, 5, "Users"),
            folder_record(11, 10, "Ada"),
            parse_ok(
                12,
                0,
                &[(11, "NOTES~1.TXT", 2), (11, "notes.txt", 1)],
                Some(TestData::NonResident(100, vec![0x11, 0x01, 0x30, 0x00])),
                0,
            ),
            file_record(13, 5, "big.bin", 1000),
            file_record(14, 10, "small.bin", 10),
            parse_ok(
                15,
                FLAG_DIRECTORY,
                &[(10, "link", 1)],
                None,
                FILE_ATTRIBUTE_REPARSE_POINT,
            ),
            file_record(16, 15, "ghost.bin", 9999),
            file_record(0, 5, "$MFT", 5000),
            folder_record(17, 5, "$Extend"),
            file_record(18, 17, "$UsnJrnl", 7000),
            file_record(19, 99, "orphan.bin", 555),
            parse_ok(
                20,
                FLAG_DIRECTORY,
                &[(5, "Loop", 1), (21, "LoopAgain", 1)],
                None,
                0,
            ),
            folder_record(21, 20, "Back"),
        ];
        records.reverse();
        let built = build_usage_tree(root, records, 2);
        assert!(built.root_found);
        assert_eq!(built.total_bytes, 1110);
        assert_eq!(built.total_files, 3);
        assert_eq!(built.root.path, root);
        assert_eq!(built.root.size, 1110);
        assert_eq!(built.root.files, 3);
        assert!(!built.root.deleted && !built.root.removed);
        assert_eq!(built.root.children.len(), 2);
        assert_eq!(built.root.children[0].name, "Users");
        assert_eq!(built.root.children[0].size, 110);
        assert_eq!(built.root.children[0].files, 2);
        assert_eq!(built.root.children[1].name, "Loop");
        assert_eq!(built.root.children[1].size, 0);
        assert_eq!(built.root.file_entries.len(), 1);
        assert_eq!(built.root.file_entries[0].name, "big.bin");
        assert_eq!(built.root.file_entries[0].size, 1000);
        assert!(!built.root.file_entries[0].deleted);
        let users = &built.root.children[0];
        assert_eq!(users.children.len(), 1);
        assert_eq!(users.children[0].name, "Ada");
        assert_eq!(users.children[0].path, root.join("Users").join("Ada"));
        assert_eq!(users.children[0].size, 100);
        assert_eq!(users.children[0].files, 1);
        assert!(users.children[0].children.is_empty());
        assert_eq!(users.file_entries.len(), 1);
        assert_eq!(users.file_entries[0].name, "small.bin");
        assert_eq!(users.file_entries[0].size, 10);
        assert!(!users.file_entries[0].deleted);
        assert_eq!(users.children[0].file_entries.len(), 1);
        assert_eq!(users.children[0].file_entries[0].name, "notes.txt");
        assert_eq!(users.children[0].file_entries[0].size, 100);
        assert!(!users.children[0].file_entries[0].deleted);
        assert_eq!(built.root.children[1].children.len(), 1);
        assert_eq!(built.root.children[1].children[0].name, "Back");
        assert!(built.root.children[1].children[0].children.is_empty());
        assert!(built.root.children[1].file_entries.is_empty());
        assert!(built.root.children[1].children[0].file_entries.is_empty());
        let all_names: Vec<&str> = [&built.root, users, &users.children[0]]
            .iter()
            .flat_map(|node| node.file_entries.iter().map(|file| file.name.as_str()))
            .collect();
        assert!(!all_names.contains(&"ghost.bin"));
        assert!(!all_names.contains(&"$UsnJrnl"));
        assert!(!all_names.contains(&"NOTES~1.TXT"));
        assert_eq!(built.skipped, 1);
        assert_eq!(built.top_files.len(), 2);
        assert_eq!(built.top_files[0].size, 1000);
        assert_eq!(built.top_files[0].path, root.join("big.bin"));
        assert_eq!(built.top_files[1].size, 100);
        assert_eq!(
            built.top_files[1].path,
            root.join("Users").join("Ada").join("notes.txt")
        );
        assert!(built.top_files.iter().all(|file| file.modified.is_none()));
    }

    #[test]
    fn keeps_the_largest_files_in_order() {
        let root = Path::new("mft-root");
        let records = vec![
            parse_ok(5, FLAG_DIRECTORY, &[(5, ".", 3)], None, 0),
            file_record(10, 5, "a.bin", 5),
            file_record(11, 5, "b.bin", 50),
            file_record(12, 5, "c.bin", 20),
            file_record(13, 5, "d.bin", 40),
            file_record(14, 5, "e.bin", 10),
        ];
        let built = build_usage_tree(root, records, 3);
        let sizes: Vec<u64> = built.top_files.iter().map(|file| file.size).collect();
        assert_eq!(sizes, vec![50, 40, 20]);
        assert_eq!(built.total_files, 5);
        assert_eq!(built.top_files.len(), 3);
        assert_eq!(built.top_files[0].path, root.join("b.bin"));
        let names: Vec<&str> = built
            .root
            .file_entries
            .iter()
            .map(|file| file.name.as_str())
            .collect();
        assert_eq!(names, vec!["b.bin", "d.bin", "c.bin", "e.bin", "a.bin"]);
        let sizes: Vec<u64> = built
            .root
            .file_entries
            .iter()
            .map(|file| file.size)
            .collect();
        assert_eq!(sizes, vec![50, 40, 20, 10, 5]);

        let tie = vec![
            parse_ok(5, FLAG_DIRECTORY, &[(5, ".", 3)], None, 0),
            file_record(10, 5, "beta.bin", 30),
            file_record(11, 5, "alpha.bin", 30),
        ];
        let built = build_usage_tree(root, tie, 1);
        assert_eq!(built.top_files.len(), 1);
        assert_eq!(built.top_files[0].path, root.join("alpha.bin"));
        let names: Vec<&str> = built
            .root
            .file_entries
            .iter()
            .map(|file| file.name.as_str())
            .collect();
        assert_eq!(names, vec!["alpha.bin", "beta.bin"]);
    }

    #[test]
    fn missing_root_record_is_reported() {
        let root = Path::new("mft-root");
        let records = vec![file_record(13, 5, "big.bin", 1000)];
        let built = build_usage_tree(root, records, 10);
        assert!(!built.root_found);
        assert_eq!(built.total_bytes, 0);
        assert!(built.top_files.is_empty());
        assert!(built.root.file_entries.is_empty());
    }

    #[test]
    fn drive_letter_only_accepts_drive_roots() {
        // Path syntax is checked from the text so this runs on every host.
        assert_eq!(drive_letter(Path::new(r"C:\")), Some('C'));
        assert_eq!(drive_letter(Path::new("d:/")), Some('D'));
        assert_eq!(drive_letter(Path::new(r"\\?\E:\")), Some('E'));
        assert_eq!(drive_letter(Path::new(r"C:\Users")), None);
        assert_eq!(drive_letter(Path::new("/tmp")), None);
        assert_eq!(drive_letter(Path::new(r"\\server\share")), None);
    }
}
