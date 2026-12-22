//! Read-only file system change watching for the Files folder map.
//!
//! `parse_notify_deletions` is pure and host-tested. Spawning the Windows
//! directory watcher is Windows-only. Nothing here changes files.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Sender;
use std::sync::Arc;

#[cfg(windows)]
use std::os::windows::ffi::OsStrExt;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WatchEvent {
    /// Paths that were deleted or renamed away.
    pub deleted: Vec<PathBuf>,
    /// True when Windows dropped notifications because changes came too fast.
    pub overflow: bool,
    /// True when a location could not be watched.
    pub failed: bool,
}

/// FILE_ACTION_REMOVED: the file was deleted.
const FILE_ACTION_REMOVED: u32 = 0x0002;
/// FILE_ACTION_RENAMED_OLD_NAME: the file was renamed; the old name is gone.
const FILE_ACTION_RENAMED_OLD_NAME: u32 = 0x0004;
/// Size of the fixed FILE_NOTIFY_INFORMATION header before the file name.
const NOTIFY_HEADER_BYTES: usize = 12;

/// Parse one FILE_NOTIFY_INFORMATION buffer and return the full paths of
/// deleted entries and old names of renamed entries. Malformed or truncated
/// entries are ignored. This function never panics.
pub fn parse_notify_deletions(root: &Path, buffer: &[u8]) -> Vec<PathBuf> {
    let mut deleted = Vec::new();
    let mut offset = 0usize;
    while offset + NOTIFY_HEADER_BYTES <= buffer.len() {
        let next = read_u32(buffer, offset) as usize;
        let action = read_u32(buffer, offset + 4);
        let name_len = read_u32(buffer, offset + 8) as usize;
        let name_start = offset + NOTIFY_HEADER_BYTES;
        if let Some(name_end) = name_start.checked_add(name_len) {
            if name_end <= buffer.len()
                && name_len >= 2
                && name_len % 2 == 0
                && (action == FILE_ACTION_REMOVED || action == FILE_ACTION_RENAMED_OLD_NAME)
            {
                let units: Vec<u16> = buffer[name_start..name_end]
                    .chunks_exact(2)
                    .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                    .collect();
                let name = String::from_utf16_lossy(&units);
                let name = name.trim_end_matches('\0');
                if !name.is_empty() {
                    deleted.push(root.join(name));
                }
            }
        }
        if next == 0 {
            break;
        }
        // Malformed buffers can loop or read out of bounds. A next entry must
        // move forward and still have room for its fixed header.
        match offset.checked_add(next) {
            Some(next_offset)
                if next_offset > offset
                    && next_offset + NOTIFY_HEADER_BYTES <= buffer.len() =>
            {
                offset = next_offset;
            }
            _ => break,
        }
    }
    deleted
}

fn read_u32(buffer: &[u8], at: usize) -> u32 {
    let end = at.saturating_add(4);
    if end > buffer.len() {
        return 0;
    }
    u32::from_le_bytes([buffer[at], buffer[at + 1], buffer[at + 2], buffer[at + 3]])
}

/// Start read-only deletion watching for `roots`. Spawns one background thread
/// per root and sends events on `tx` until `stop` is set or `tx` is dropped.
pub fn spawn_watch(roots: Vec<PathBuf>, stop: Arc<AtomicBool>, tx: Sender<WatchEvent>) {
    #[cfg(windows)]
    {
        for root in roots {
            let stop = Arc::clone(&stop);
            let tx = tx.clone();
            std::thread::spawn(move || watch_root(&root, &stop, &tx));
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (roots, stop, tx);
    }
}

#[cfg(windows)]
fn watch_root(root: &Path, stop: &AtomicBool, tx: &Sender<WatchEvent>) {
    use std::ffi::c_void;
    use std::sync::atomic::Ordering;

    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{
        CloseHandle, ERROR_IO_INCOMPLETE, ERROR_IO_PENDING, ERROR_NOTIFY_ENUM_DIR, HANDLE,
    };
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, ReadDirectoryChangesW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED,
        FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME,
        FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows::Win32::System::Threading::{CreateEventW, ResetEvent, WaitForSingleObject};
    use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

    /// Number of u64 values that make a 64 KB buffer aligned for Windows.
    const BUFFER_WORDS: usize = 64 * 1024 / 8;
    const WAIT_OBJECT_0: u32 = 0;
    const WAIT_TIMEOUT: u32 = 0x0000_0102;

    struct OwnedHandle(HANDLE);

    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                // SAFETY: this guard owns the handle from CreateFileW or
                // CreateEventW and closes it once here.
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }

    fn win32_code(error: &windows::core::Error) -> u32 {
        // Win32 errors arrive as HRESULT_FROM_WIN32 values in the low 16 bits.
        error.code().0 as u32 & 0xFFFF
    }

    let mut wide: Vec<u16> = root.as_os_str().encode_wide().collect();
    wide.push(0);
    // SAFETY: `wide` is a valid null-terminated UTF-16 path that outlives the
    // call. The returned handle is owned by `dir` and closed on every path.
    let dir_raw = unsafe {
        CreateFileW(
            PCWSTR(wide.as_ptr()),
            FILE_LIST_DIRECTORY.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
            None,
        )
    };
    let dir = match dir_raw {
        Ok(handle) => OwnedHandle(handle),
        Err(_) => {
            let _ = tx.send(WatchEvent {
                failed: true,
                ..WatchEvent::default()
            });
            return;
        }
    };
    // SAFETY: anonymous manual-reset event with no name; the returned handle is
    // owned by `event` and closed on every path.
    let event = match unsafe { CreateEventW(None, true, false, PCWSTR::null()) } {
        Ok(handle) => OwnedHandle(handle),
        Err(_) => {
            let _ = tx.send(WatchEvent {
                failed: true,
                ..WatchEvent::default()
            });
            return;
        }
    };

    let mut storage = vec![0u64; BUFFER_WORDS];
    let filter = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME;
    let send_failed = || {
        let _ = tx.send(WatchEvent {
            failed: true,
            ..WatchEvent::default()
        });
    };

    loop {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        // SAFETY: `event.0` is a valid event handle owned above.
        unsafe {
            let _ = ResetEvent(event.0);
        }
        let mut overlapped = OVERLAPPED {
            hEvent: event.0,
            ..Default::default()
        };
        let byte_len = (BUFFER_WORDS * std::mem::size_of::<u64>()) as u32;
        // SAFETY: `storage` is a live, 8-byte-aligned 64 KB allocation, so it
        // meets the alignment requirement for ReadDirectoryChangesW. The
        // OVERLAPPED value stays at a fixed address for the whole operation and
        // is not moved while Windows owns it.
        let issued = unsafe {
            ReadDirectoryChangesW(
                dir.0,
                storage.as_mut_ptr().cast::<c_void>(),
                byte_len,
                true,
                filter,
                None,
                Some(&mut overlapped),
                None,
            )
        };
        if let Err(error) = issued {
            if win32_code(&error) != ERROR_IO_PENDING.0 {
                send_failed();
                break;
            }
        }

        let mut bytes = 0u32;
        // Overlapped ReadDirectoryChangesW may return Ok even while the read
        // is still pending, so always poll GetOverlappedResult until it is
        // complete. Wait on the event in short slices to notice `stop`.
        let completed = loop {
            if stop.load(Ordering::Relaxed) {
                // SAFETY: the OVERLAPPED stays valid for the call; cancel ends
                // the pending read and the wait below drains it before the
                // handle is closed.
                unsafe {
                    let _ = CancelIoEx(dir.0, Some(&overlapped));
                    let mut ignored = 0u32;
                    let _ = GetOverlappedResult(dir.0, &overlapped, &mut ignored, true);
                }
                return;
            }
            let mut ready = 0u32;
            // SAFETY: `overlapped` is valid for the duration of the operation
            // issued above and `ready` is a valid out pointer.
            match unsafe { GetOverlappedResult(dir.0, &overlapped, &mut ready, false) } {
                Ok(()) => {
                    bytes = ready;
                    break true;
                }
                Err(error) if win32_code(&error) == ERROR_IO_INCOMPLETE.0 => {
                    // SAFETY: `event.0` is a valid event handle owned above.
                    let wait = unsafe { WaitForSingleObject(event.0, 250) };
                    if wait.0 != WAIT_OBJECT_0 && wait.0 != WAIT_TIMEOUT {
                        send_failed();
                        return;
                    }
                }
                Err(error) if win32_code(&error) == ERROR_NOTIFY_ENUM_DIR.0 => {
                    let _ = tx.send(WatchEvent {
                        overflow: true,
                        ..WatchEvent::default()
                    });
                    break false;
                }
                Err(_) => {
                    send_failed();
                    return;
                }
            }
        };
        if !completed {
            continue;
        }
        if bytes == 0 {
            // A zero-byte completion means the buffer overflowed and Windows
            // dropped notifications.
            let _ = tx.send(WatchEvent {
                overflow: true,
                ..WatchEvent::default()
            });
            continue;
        }
        let size = (bytes as usize).min(storage.len() * std::mem::size_of::<u64>());
        // SAFETY: `storage` is initialized for its full length and `size` is
        // clamped to the same allocation. The slice is only read before the
        // next call overwrites the buffer.
        let raw = unsafe { std::slice::from_raw_parts(storage.as_ptr().cast::<u8>(), size) };
        let deleted = parse_notify_deletions(root, raw);
        if !deleted.is_empty()
            && tx
                .send(WatchEvent {
                    deleted,
                    overflow: false,
                    failed: false,
                })
                .is_err()
        {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notify_entry(action: u32, name: &str) -> Vec<u8> {
        let units: Vec<u16> = name.encode_utf16().collect();
        let mut entry = Vec::new();
        entry.extend_from_slice(&0u32.to_le_bytes());
        entry.extend_from_slice(&action.to_le_bytes());
        entry.extend_from_slice(&((units.len() * 2) as u32).to_le_bytes());
        for unit in units {
            entry.extend_from_slice(&unit.to_le_bytes());
        }
        entry
    }

    fn notify_buffer(entries: &[(u32, &str)]) -> Vec<u8> {
        let mut buffer = Vec::new();
        for (index, (action, name)) in entries.iter().enumerate() {
            let start = buffer.len();
            let mut entry = notify_entry(*action, name);
            if index + 1 < entries.len() {
                let padded = (entry.len() + 3) & !3;
                entry.resize(padded, 0);
                entry[0..4].copy_from_slice(&(padded as u32).to_le_bytes());
            }
            buffer.extend_from_slice(&entry);
            debug_assert_eq!(buffer.len(), start + entry.len());
        }
        buffer
    }

    #[test]
    fn fswatch_parses_removed_entries_and_ignores_other_actions() {
        let root = Path::new("scan-root");
        let buffer = notify_buffer(&[
            (FILE_ACTION_REMOVED, "old.bin"),
            (0x0001, "added.bin"),
            (0x0003, "still-here.bin"),
            (FILE_ACTION_RENAMED_OLD_NAME, "moved-away.bin"),
            (0x0005, "moved-to.bin"),
        ]);
        let deleted = parse_notify_deletions(root, &buffer);
        assert_eq!(
            deleted,
            vec![root.join("old.bin"), root.join("moved-away.bin")]
        );
    }

    #[test]
    fn fswatch_parses_nested_paths_and_linked_entries() {
        let root = Path::new("scan-root");
        let buffer = notify_buffer(&[
            (FILE_ACTION_REMOVED, r"Games\demo\data.bin"),
            (FILE_ACTION_REMOVED, "notes.txt"),
        ]);
        let deleted = parse_notify_deletions(root, &buffer);
        assert_eq!(
            deleted,
            vec![
                root.join(r"Games\demo\data.bin"),
                root.join("notes.txt")
            ]
        );
    }

    #[test]
    fn fswatch_ignores_malformed_and_truncated_buffers() {
        let root = Path::new("scan-root");
        assert!(parse_notify_deletions(root, &[]).is_empty());
        assert!(parse_notify_deletions(root, &[0u8; 4]).is_empty());

        let mut header_only = Vec::new();
        header_only.extend_from_slice(&0u32.to_le_bytes());
        header_only.extend_from_slice(&FILE_ACTION_REMOVED.to_le_bytes());
        header_only.extend_from_slice(&20u32.to_le_bytes());
        assert!(parse_notify_deletions(root, &header_only).is_empty());

        let mut truncated = notify_entry(FILE_ACTION_REMOVED, "missing.bin");
        truncated.truncate(truncated.len() - 3);
        assert!(parse_notify_deletions(root, &truncated).is_empty());

        let mut odd_name = notify_entry(FILE_ACTION_REMOVED, "odd.bin");
        odd_name[8..12].copy_from_slice(&3u32.to_le_bytes());
        assert!(parse_notify_deletions(root, &odd_name).is_empty());

        let empty_name = notify_entry(FILE_ACTION_REMOVED, "");
        assert!(parse_notify_deletions(root, &empty_name).is_empty());

        let mut backwards = notify_buffer(&[(FILE_ACTION_REMOVED, "a.bin")]);
        backwards[0..4].copy_from_slice(&3u32.to_le_bytes());
        backwards.extend_from_slice(&notify_entry(FILE_ACTION_REMOVED, "b.bin"));
        let deleted = parse_notify_deletions(root, &backwards);
        assert_eq!(deleted, vec![root.join("a.bin")]);

        let mut backwards_loop = notify_buffer(&[(FILE_ACTION_REMOVED, "loop.bin")]);
        backwards_loop[0..4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(
            parse_notify_deletions(root, &backwards_loop),
            vec![root.join("loop.bin")]
        );
    }

    #[cfg(windows)]
    #[test]
    fn fswatch_watch_reports_deleted_file_in_temp_folder() {
        use std::sync::atomic::Ordering;
        use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "ferrite-fswatch-test-{}-{}",
            std::process::id(),
            nanos
        ));
        std::fs::create_dir_all(&root).expect("create watch test folder");
        let (tx, rx) = std::sync::mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        spawn_watch(vec![root.clone()], stop.clone(), tx);
        std::thread::sleep(Duration::from_millis(300));
        let file = root.join("probe.txt");
        std::fs::write(&file, b"x").expect("write probe");
        std::thread::sleep(Duration::from_millis(200));
        std::fs::remove_file(&file).expect("remove probe");
        let deadline = Instant::now() + Duration::from_secs(4);
        let mut deleted = Vec::new();
        let mut failed = false;
        while Instant::now() < deadline {
            match rx.recv_timeout(Duration::from_millis(200)) {
                Ok(event) => {
                    failed |= event.failed;
                    deleted.extend(event.deleted);
                    if failed || deleted.iter().any(|path| path == &file) {
                        break;
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        stop.store(true, Ordering::Relaxed);
        let _ = std::fs::remove_dir_all(&root);
        assert!(!failed, "watcher reported a failure");
        assert!(
            deleted.iter().any(|path| path == &file),
            "deleted path not reported; got {deleted:?}"
        );
    }

    #[test]
    fn fswatch_handles_nul_padded_names() {
        let root = Path::new("scan-root");
        let mut entry = notify_entry(FILE_ACTION_REMOVED, "padded.bin\0");
        // Trim the trailing NUL when building the buffer so the raw entry has one.
        let units: Vec<u16> = "padded.bin\0".encode_utf16().collect();
        entry[8..12].copy_from_slice(&((units.len() * 2) as u32).to_le_bytes());
        entry.truncate(NOTIFY_HEADER_BYTES);
        for unit in units {
            entry.extend_from_slice(&unit.to_le_bytes());
        }
        assert_eq!(
            parse_notify_deletions(root, &entry),
            vec![root.join("padded.bin")]
        );
    }
}
