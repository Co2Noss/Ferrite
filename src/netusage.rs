//! Per-process network byte counters from a real-time ETW session.
//!
//! Windows has no simple API for per-process network use. The kernel TCP/IP
//! stack reports every TCP and UDP send and receive through the
//! `Microsoft-Windows-Kernel-Network` ETW provider. Reading that session needs
//! administrator rights. When the session cannot start, the sampler reports a
//! clear reason and returns no data instead of guessing.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Instant;

use windows::core::{GUID, PCWSTR, PWSTR};
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, ERROR_SUCCESS};
use windows::Win32::System::Diagnostics::Etw::{
    CloseTrace, ControlTraceW, EnableTraceEx2, OpenTraceW, ProcessTrace, StartTraceW,
    CONTROLTRACE_HANDLE, EVENT_RECORD, EVENT_TRACE_CONTROL_STOP, EVENT_TRACE_LOGFILEW,
    EVENT_TRACE_LOGFILEW_0, EVENT_TRACE_LOGFILEW_1, EVENT_TRACE_PROPERTIES,
    EVENT_TRACE_REAL_TIME_MODE, PROCESS_TRACE_MODE_EVENT_RECORD, PROCESS_TRACE_MODE_REAL_TIME,
    WNODE_FLAG_TRACED_GUID,
};

/// `Microsoft-Windows-Kernel-Network` provider.
const KERNEL_NETWORK_PROVIDER: GUID = GUID::from_u128(0x7dd42a49_5329_4832_8dfd_43d979153a88);
/// Data-sent and data-received events for TCP/UDP over IPv4 and IPv6.
const NETWORK_DATA_EVENTS: [u16; 8] = [10, 11, 26, 27, 42, 43, 58, 59];
/// EVENT_CONTROL_CODE_ENABLE_PROVIDER.
const ENABLE_PROVIDER: u32 = 1;
/// TRACE_LEVEL_VERBOSE.
const TRACE_LEVEL_VERBOSE: u8 = 5;
/// KERNEL_NETWORK_KEYWORD_IPV4 | KERNEL_NETWORK_KEYWORD_IPV6.
const NETWORK_KEYWORDS: u64 = 0x10 | 0x20;
const SESSION_NAME: &str = "FerriteNetworkUsage";

type Totals = Arc<Mutex<HashMap<u32, u64>>>;

struct RunningSession {
    control: CONTROLTRACE_HANDLE,
    name: Vec<u16>,
    thread: Option<thread::JoinHandle<()>>,
}

/// Owns the real-time ETW session for the Processes page and turns cumulative
/// per-PID byte totals into bytes-per-second rates.
pub struct NetworkUsage {
    totals: Totals,
    last: HashMap<u32, u64>,
    last_at: Option<Instant>,
    session: Option<RunningSession>,
    reason: Option<String>,
}

impl NetworkUsage {
    /// Start a real-time network session. On failure the sampler stays off and
    /// [`Self::unavailable_reason`] explains why.
    pub fn start() -> Self {
        match Self::try_start() {
            Ok((totals, session)) => Self {
                totals,
                last: HashMap::new(),
                last_at: None,
                session: Some(session),
                reason: None,
            },
            Err(reason) => Self {
                totals: Arc::new(Mutex::new(HashMap::new())),
                last: HashMap::new(),
                last_at: None,
                session: None,
                reason: Some(reason),
            },
        }
    }

    /// Why network rates are unavailable, or `None` when the sampler is live.
    pub fn unavailable_reason(&self) -> Option<&str> {
        self.reason.as_deref()
    }

    /// True when the real-time session is running.
    pub fn is_active(&self) -> bool {
        self.session.is_some()
    }

    /// Bytes per second for each requested PID since the previous call.
    /// Returns an empty map when the sampler is unavailable.
    pub fn sample(&mut self, pids: &[u32]) -> HashMap<u32, f64> {
        if self.session.is_none() {
            return HashMap::new();
        }
        let now = Instant::now();
        let elapsed = self
            .last_at
            .map(|previous| now.duration_since(previous).as_secs_f64())
            .unwrap_or(0.0);
        self.last_at = Some(now);
        let totals = self
            .totals
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default();

        let mut rates = HashMap::with_capacity(pids.len());
        for &pid in pids {
            let current = totals.get(&pid).copied().unwrap_or(0);
            let previous = self.last.get(&pid).copied().unwrap_or(0);
            let delta = current.saturating_sub(previous);
            let rate = if elapsed > 0.0 {
                delta as f64 / elapsed
            } else {
                0.0
            };
            rates.insert(pid, rate);
        }
        self.last = totals;
        rates
    }

    fn try_start() -> Result<(Totals, RunningSession), String> {
        if !crate::winutil::is_elevated() {
            return Err(
                "Network usage requires administrator rights. Run Ferrite as administrator to see per-app network rates."
                    .to_string(),
            );
        }

        let name = wide_null(SESSION_NAME);
        // Stop a stale session left behind by an earlier run so StartTraceW can
        // reuse the name.
        stop_session(CONTROLTRACE_HANDLE::default(), &name);

        let mut control = CONTROLTRACE_HANDLE::default();
        let mut buffer = Vec::new();
        // SAFETY: `name` and `buffer` stay alive for the call, and
        // `build_properties` returns a valid, initialized properties block.
        let status = unsafe {
            let props = build_properties(&name, &mut buffer);
            StartTraceW(&mut control, PCWSTR(name.as_ptr()), props)
        };
        if status == ERROR_ALREADY_EXISTS {
            stop_session(CONTROLTRACE_HANDLE::default(), &name);
            buffer.clear();
            // SAFETY: same as above; this retry runs only once.
            let retry = unsafe {
                let props = build_properties(&name, &mut buffer);
                StartTraceW(&mut control, PCWSTR(name.as_ptr()), props)
            };
            if retry != ERROR_SUCCESS {
                return Err(format!(
                    "Could not start the network trace session (Windows error {}).",
                    retry.0
                ));
            }
        } else if status != ERROR_SUCCESS {
            return Err(format!(
                "Could not start the network trace session (Windows error {}).",
                status.0
            ));
        }

        // SAFETY: `control` is the live session handle and the provider GUID is
        // a valid constant.
        let enabled = unsafe {
            EnableTraceEx2(
                control,
                &KERNEL_NETWORK_PROVIDER,
                ENABLE_PROVIDER,
                TRACE_LEVEL_VERBOSE,
                NETWORK_KEYWORDS,
                0,
                0,
                None,
            )
        };
        if enabled != ERROR_SUCCESS {
            stop_session(control, &name);
            return Err(format!(
                "Could not enable the network trace provider (Windows error {}).",
                enabled.0
            ));
        }

        let totals: Totals = Arc::new(Mutex::new(HashMap::new()));
        let thread_totals = Arc::clone(&totals);
        let thread_name = name.clone();
        let thread = match thread::Builder::new()
            .name("ferrite-network".to_string())
            .spawn(move || run_consumer(&thread_name, thread_totals))
        {
            Ok(thread) => thread,
            Err(error) => {
                stop_session(control, &name);
                return Err(format!("Could not start the network trace worker: {error}"));
            }
        };

        Ok((
            totals,
            RunningSession {
                control,
                name,
                thread: Some(thread),
            },
        ))
    }
}

impl Drop for NetworkUsage {
    fn drop(&mut self) {
        let Some(mut session) = self.session.take() else {
            return;
        };
        let name = std::mem::take(&mut session.name);
        stop_session(session.control, &name);
        if let Some(thread) = session.thread.take() {
            let _ = thread.join();
        }
    }
}

fn wide_null(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Fill a zeroed, 8-byte-aligned buffer with `EVENT_TRACE_PROPERTIES` followed
/// by the UTF-16 session name. Returns a pointer into `buffer`.
fn build_properties(name: &[u16], buffer: &mut Vec<u64>) -> *mut EVENT_TRACE_PROPERTIES {
    let struct_size = std::mem::size_of::<EVENT_TRACE_PROPERTIES>();
    let name_bytes = name.len() * std::mem::size_of::<u16>();
    let total = struct_size + name_bytes;
    let words = total.div_ceil(8);
    buffer.clear();
    buffer.resize(words, 0);
    let base = buffer.as_mut_ptr().cast::<u8>();
    // SAFETY: the buffer is zeroed and large enough for the properties struct
    // followed by the session name at `LoggerNameOffset`.
    unsafe {
        let props = base.cast::<EVENT_TRACE_PROPERTIES>();
        (*props).Wnode.BufferSize = total as u32;
        (*props).Wnode.Flags = WNODE_FLAG_TRACED_GUID;
        (*props).LogFileMode = EVENT_TRACE_REAL_TIME_MODE;
        (*props).LoggerNameOffset = struct_size as u32;
        std::ptr::copy_nonoverlapping(
            name.as_ptr().cast::<u8>(),
            base.add(struct_size),
            name_bytes,
        );
        props
    }
}

/// Stop the named session (or the session for `control` when non-zero). Fails
/// quietly when the session does not exist.
fn stop_session(control: CONTROLTRACE_HANDLE, name: &[u16]) {
    let mut buffer = Vec::new();
    // SAFETY: `name` and `buffer` are valid for the call; stopping a missing
    // session just returns an error code that is ignored.
    unsafe {
        let props = build_properties(name, &mut buffer);
        let _ = ControlTraceW(
            control,
            PCWSTR(name.as_ptr()),
            props,
            EVENT_TRACE_CONTROL_STOP,
        );
    }
}

fn run_consumer(name: &[u16], totals: Totals) {
    let context = Arc::as_ptr(&totals) as *mut core::ffi::c_void;
    let mut logfile = EVENT_TRACE_LOGFILEW {
        LoggerName: PWSTR(name.as_ptr() as *mut u16),
        Anonymous1: EVENT_TRACE_LOGFILEW_0 {
            ProcessTraceMode: PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD,
        },
        Anonymous2: EVENT_TRACE_LOGFILEW_1 {
            EventRecordCallback: Some(on_event),
        },
        IsKernelTrace: 0,
        Context: context,
        ..Default::default()
    };
    // SAFETY: `logfile` is fully initialized and its name buffer outlives this
    // thread because the session controller owns it.
    let handle = unsafe { OpenTraceW(&mut logfile) };
    if handle.Value == u64::MAX {
        return;
    }
    // SAFETY: `handle` came from OpenTraceW. ProcessTrace blocks until the
    // session stops, and the context pointer stays valid for that whole time.
    let _ = unsafe { ProcessTrace(&[handle], None, None) };
    // SAFETY: the trace handle is closed exactly once after ProcessTrace.
    let _ = unsafe { CloseTrace(handle) };
    drop(totals);
}

/// ETW record callback. Only Kernel-Network data events are read, and only the
/// first 8 payload bytes (PID and byte count).
unsafe extern "system" fn on_event(record: *mut EVENT_RECORD) {
    if record.is_null() {
        return;
    }
    // SAFETY: ETW owns a valid record for the duration of this callback.
    let record = unsafe { &*record };
    if record.EventHeader.ProviderId != KERNEL_NETWORK_PROVIDER {
        return;
    }
    if !NETWORK_DATA_EVENTS.contains(&record.EventHeader.EventDescriptor.Id) {
        return;
    }
    if record.UserData.is_null() || record.UserDataLength < 8 || record.UserContext.is_null() {
        return;
    }
    // SAFETY: `UserData` points to at least `UserDataLength` (>= 8) payload bytes.
    let data = unsafe { std::slice::from_raw_parts(record.UserData.cast::<u8>(), 8) };
    let pid = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
    let size = u32::from_le_bytes([data[4], data[5], data[6], data[7]]) as u64;
    if pid == 0 || size == 0 {
        return;
    }
    // SAFETY: `UserContext` is the `Arc` pointer passed in
    // `EVENT_TRACE_LOGFILEW.Context`. The consumer thread keeps the `Arc`
    // alive until ProcessTrace returns, so it is valid inside this callback.
    let totals = unsafe { &*(record.UserContext as *const Mutex<HashMap<u32, u64>>) };
    if let Ok(mut guard) = totals.lock() {
        let entry = guard.entry(pid).or_insert(0);
        *entry = entry.saturating_add(size);
    }
}

#[cfg(test)]
mod tests {
    /// Event IDs used for network byte accounting.
    #[test]
    fn data_event_ids_cover_ipv4_and_ipv6_tcp_and_udp() {
        assert_eq!(super::NETWORK_DATA_EVENTS, [10, 11, 26, 27, 42, 43, 58, 59]);
    }

    #[test]
    fn session_name_is_narrow_ascii() {
        assert!(!super::SESSION_NAME.is_empty());
        assert!(super::SESSION_NAME.is_ascii());
    }
}
