//! Internet speed test against Speedtest.net's public server network.
//!
//! The test runs only when the user starts it. It fetches the HTTPS server list
//! from `www.speedtest.net` and sends HTTPS requests only to servers from that
//! list: small latency requests, and sustained parallel download and upload
//! requests. No account, API key, or third-party tool is used, and nothing is
//! sent anywhere else.
//!
//! Location discovery and location search run only after an explicit user
//! action. They fetch the Speedtest.net server list for this connection, or
//! the same list with a bounded search query, and keep HTTPS-capable servers.
//! Auto picks the nearest reachable server from the nearest candidates.
//! Picking a server uses that server directly. Redirects are refused and TLS
//! certificates are verified normally.

use std::time::Duration;

#[cfg(windows)]
use std::io::Read;
#[cfg(windows)]
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
#[cfg(windows)]
use std::sync::mpsc::{self, Sender};
#[cfg(windows)]
use std::sync::Arc;
#[cfg(windows)]
use std::thread;
#[cfg(windows)]
use std::time::Instant;

pub const SERVER_LIST_URL: &str = "https://www.speedtest.net/api/js/servers?engine=js";
pub const LATENCY_PATH: &str = "/speedtest/latency.txt";
pub const DOWNLOAD_PATH: &str = "/speedtest/download";
pub const UPLOAD_PATH: &str = "/speedtest/upload.php";
/// Label for the default automatically chosen server.
pub const AUTO_LOCATION_LABEL: &str = "Auto (nearest)";
/// Maximum characters used from a location search query.
pub const MAX_SEARCH_CHARS: usize = 80;
/// Target length of the download phase.
pub const DOWNLOAD_PHASE: Duration = Duration::from_secs(13);
/// Target length of the upload phase.
pub const UPLOAD_PHASE: Duration = Duration::from_secs(11);

/// Number of idle latency samples used for the median.
pub const LATENCY_SAMPLES: usize = 5;

/// Maximum servers kept from the Speedtest.net list response.
const MAX_SERVERS: usize = 20;
/// Maximum server list response bytes read.
#[cfg(windows)]
const MAX_SERVER_LIST_BYTES: u64 = 512 * 1024;
/// Maximum characters kept from one server label field.
const MAX_TEXT_CHARS: usize = 96;
/// Number of nearest servers probed when Auto picks a server.
#[cfg(windows)]
const AUTO_CANDIDATES: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpeedPhase {
    Latency,
    Download,
    Upload,
}

impl SpeedPhase {
    pub fn label(self) -> &'static str {
        match self {
            SpeedPhase::Latency => "Measuring latency",
            SpeedPhase::Download => "Testing download",
            SpeedPhase::Upload => "Testing upload",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SpeedTestResult {
    pub download_mbps: f64,
    pub upload_mbps: f64,
    /// Median idle round-trip time to the test server, in milliseconds.
    pub latency_ms: f64,
    /// Average change between consecutive idle latency samples, in milliseconds.
    pub jitter_ms: f64,
    /// Test server label, for example `Lancaster, PA (Lancaster-Lebanon IU13)`.
    pub server: String,
    pub download_bytes: u64,
    pub upload_bytes: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SpeedTestProgress {
    pub phase: SpeedPhase,
    pub current_mbps: Option<f64>,
    pub transferred_bytes: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SpeedOutcome {
    Completed(SpeedTestResult),
    Cancelled,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum SpeedTestEvent {
    Progress(SpeedTestProgress),
    Finished(SpeedOutcome),
}

/// A Speedtest.net test server found by explicit discovery.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpeedLocation {
    pub id: String,
    /// Server location name from Speedtest.net, for example `Lancaster, PA`.
    pub name: String,
    /// Country name from Speedtest.net, for example `Japan`.
    pub country: String,
    pub sponsor: String,
    /// Server host and port used for HTTPS requests, for example
    /// `speed.example.test:8080`.
    pub host: String,
}

impl SpeedLocation {
    /// Menu label such as `Lancaster, PA, United States (Lancaster-Lebanon IU13)`.
    pub fn label(&self) -> String {
        let name = self.name.trim();
        let country = self.country.trim();
        let sponsor = self.sponsor.trim();
        let place = match (name.is_empty(), country.is_empty()) {
            (false, false) => format!("{name}, {country}"),
            (false, true) => name.to_string(),
            (true, false) => country.to_string(),
            (true, true) => String::new(),
        };
        match (place.is_empty(), sponsor.is_empty()) {
            (false, false) => format!("{place} ({sponsor})"),
            (false, true) => place,
            (true, false) => sponsor.to_string(),
            (true, true) => self.host.clone(),
        }
    }

    /// True when the search text matches the location name, country, or sponsor.
    pub fn matches_query(&self, query: &str) -> bool {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return true;
        }
        self.name.to_lowercase().contains(&query)
            || self.country.to_lowercase().contains(&query)
            || self.sponsor.to_lowercase().contains(&query)
    }
}

fn clean_text(value: Option<&str>, max_chars: usize) -> String {
    let Some(value) = value else {
        return String::new();
    };
    let words: Vec<&str> = value.split_whitespace().collect();
    words
        .join(" ")
        .chars()
        .take(max_chars)
        .collect::<String>()
        .trim()
        .to_string()
}

fn id_text(value: Option<&serde_json::Value>) -> String {
    match value {
        Some(serde_json::Value::String(text)) => clean_text(Some(text), 64),
        Some(serde_json::Value::Number(number)) => number.to_string(),
        _ => String::new(),
    }
}

fn https_functional(item: &serde_json::Value) -> bool {
    match item.get("https_functional") {
        Some(serde_json::Value::Bool(value)) => *value,
        Some(value) => value.as_u64() == Some(1),
        None => false,
    }
}

fn valid_server_host(host: &str) -> bool {
    if host.is_empty() || host.len() > 260 || !host.is_ascii() {
        return false;
    }
    let Some((name, port)) = host.rsplit_once(':') else {
        return false;
    };
    if name.is_empty()
        || name.len() > 253
        || port.is_empty()
        || port.len() > 5
        || !port.bytes().all(|byte| byte.is_ascii_digit())
    {
        return false;
    }
    let Ok(port_number) = port.parse::<u16>() else {
        return false;
    };
    if port_number == 0 {
        return false;
    }
    name.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    })
}

/// Parse the Speedtest.net server list JSON. Keeps only HTTPS-capable servers
/// with a valid `host:port`, removes duplicates, and sorts by distance.
pub fn parse_servers(json: &str) -> Vec<SpeedLocation> {
    let Ok(serde_json::Value::Array(items)) = serde_json::from_str::<serde_json::Value>(json)
    else {
        return Vec::new();
    };
    let mut servers: Vec<(Option<u64>, SpeedLocation)> = Vec::new();
    for item in items {
        if servers.len() >= MAX_SERVERS {
            break;
        }
        let host = clean_text(item.get("host").and_then(|value| value.as_str()), 260);
        if !valid_server_host(&host) || !https_functional(&item) {
            continue;
        }
        let mut id = id_text(item.get("id"));
        if id.is_empty() {
            id = host.clone();
        }
        if servers
            .iter()
            .any(|(_, server)| server.id == id || server.host == host)
        {
            continue;
        }
        let location = SpeedLocation {
            id,
            name: clean_text(
                item.get("name").and_then(|value| value.as_str()),
                MAX_TEXT_CHARS,
            ),
            country: clean_text(
                item.get("country").and_then(|value| value.as_str()),
                MAX_TEXT_CHARS,
            ),
            sponsor: clean_text(
                item.get("sponsor").and_then(|value| value.as_str()),
                MAX_TEXT_CHARS,
            ),
            host,
        };
        let distance = item.get("distance").and_then(|value| value.as_u64());
        servers.push((distance, location));
    }
    servers.sort_by(|(a_distance, a), (b_distance, b)| {
        a_distance
            .unwrap_or(u64::MAX)
            .cmp(&b_distance.unwrap_or(u64::MAX))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.id.cmp(&b.id))
    });
    servers.into_iter().map(|(_, server)| server).collect()
}

fn query_match_rank(location: &SpeedLocation, query_lower: &str) -> u8 {
    if location.name.to_lowercase().contains(query_lower) {
        0
    } else if location.country.to_lowercase().contains(query_lower) {
        1
    } else if location.sponsor.to_lowercase().contains(query_lower) {
        2
    } else {
        3
    }
}

/// Put search results whose location or country matches the query before
/// sponsor-only matches. Within each group, keep the existing distance order.
pub fn rank_search_locations(locations: &mut [SpeedLocation], query: &str) {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return;
    }
    locations.sort_by_key(|location| query_match_rank(location, &query));
}

fn server_origin(location: &SpeedLocation) -> String {
    format!("https://{}", location.host)
}

/// Latency endpoint on the selected Speedtest.net server.
pub fn latency_url(location: &SpeedLocation) -> String {
    format!("{}{LATENCY_PATH}", server_origin(location))
}

/// Download endpoint for a response body of `bytes` bytes.
pub fn download_url(location: &SpeedLocation, bytes: u64) -> String {
    format!("{}{DOWNLOAD_PATH}?size={bytes}", server_origin(location))
}

/// Upload endpoint on the selected Speedtest.net server.
pub fn upload_url(location: &SpeedLocation) -> String {
    format!("{}{UPLOAD_PATH}", server_origin(location))
}

/// Build the Speedtest.net server list URL. A non-empty `search` is trimmed,
/// limited to 80 characters, and percent-encoded as the `search` query value.
pub fn server_list_url(search: Option<&str>) -> String {
    let query = clean_text(search, MAX_SEARCH_CHARS);
    if query.is_empty() {
        SERVER_LIST_URL.to_string()
    } else {
        format!(
            "{SERVER_LIST_URL}&search={}",
            encode_query_component(&query)
        )
    }
}

fn encode_query_component(value: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut encoded = String::with_capacity(value.len());
    for &byte in value.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(byte as char);
        } else {
            encoded.push('%');
            encoded.push(HEX[(byte >> 4) as usize] as char);
            encoded.push(HEX[(byte & 0x0F) as usize] as char);
        }
    }
    encoded
}

/// Read the byte count reported by a Speedtest.net upload response.
pub fn parse_upload_size(body: &str) -> Option<u64> {
    body.lines().find_map(|line| {
        line.trim()
            .strip_prefix("size=")
            .and_then(|value| value.trim().parse::<u64>().ok())
    })
}

fn validate_upload_response(body: &str, expected_bytes: u64) -> Result<(), String> {
    let Some(reported) = parse_upload_size(body) else {
        return Err(
            "Speedtest.net upload response did not report the accepted byte count.".to_string(),
        );
    };
    if reported != expected_bytes {
        return Err(format!(
            "Speedtest.net accepted {reported} of {expected_bytes} bytes for the upload test."
        ));
    }
    Ok(())
}

/// Convert a byte count and elapsed time to megabits per second (decimal).
pub fn mbps(bytes: u64, elapsed: Duration) -> Option<f64> {
    if bytes == 0 || elapsed.is_zero() {
        return None;
    }
    let seconds = elapsed.as_secs_f64();
    if seconds <= 0.0 || !seconds.is_finite() {
        return None;
    }
    Some(bytes as f64 * 8.0 / seconds / 1_000_000.0)
}

/// Format a speed in Mbps with a precision that suits its size.
pub fn format_speed(mbps: f64) -> String {
    if !mbps.is_finite() || mbps < 0.0 {
        return "—".to_string();
    }
    if mbps >= 10.0 {
        format!("{mbps:.1} Mbps")
    } else {
        format!("{mbps:.2} Mbps")
    }
}

/// Median latency and average jitter from latency samples in milliseconds.
///
/// Latency is the median of the samples. Jitter is the average absolute change
/// between consecutive samples, in the order they were measured.
pub fn latency_stats(samples_ms: &[f64]) -> Option<(f64, f64)> {
    let samples: Vec<f64> = samples_ms
        .iter()
        .copied()
        .filter(|value| value.is_finite() && *value >= 0.0)
        .collect();
    if samples.is_empty() {
        return None;
    }
    let mut sorted = samples.clone();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let count = sorted.len();
    let median = if count % 2 == 1 {
        sorted[count / 2]
    } else {
        (sorted[count / 2 - 1] + sorted[count / 2]) / 2.0
    };
    let jitter = if samples.len() < 2 {
        0.0
    } else {
        let total: f64 = samples
            .windows(2)
            .map(|pair| (pair[1] - pair[0]).abs())
            .sum();
        total / (samples.len() - 1) as f64
    };
    Some((median, jitter))
}

#[cfg(windows)]
const READ_BUFFER_BYTES: usize = 64 * 1024;
#[cfg(windows)]
const USER_AGENT: &str = concat!("Ferrite/", env!("CARGO_PKG_VERSION"));
/// Number of parallel connections used during each transfer phase.
#[cfg(windows)]
const STREAM_COUNT: usize = 4;
/// The start of each phase lets connections reach steady speed and is not
/// included in the reported result.
#[cfg(windows)]
const WARMUP: Duration = Duration::from_secs(1);
/// Bounds for one adaptive download or upload request.
const MIN_CHUNK_BYTES: u64 = 100_000;
const MAX_CHUNK_BYTES: u64 = 25_000_000;
const CHUNK_STEP_BYTES: u64 = 100_000;
/// Target time for one request before the next size is chosen.
const TARGET_CHUNK_TIME: Duration = Duration::from_millis(500);

/// Pick the next request size so one request takes about half a second.
/// Sizes stay between 100 kB and 25 MB.
pub fn next_chunk_bytes(transferred_bytes: u64, elapsed: Duration) -> u64 {
    let seconds = elapsed.as_secs_f64();
    if transferred_bytes == 0 || !seconds.is_finite() || seconds <= 0.0 {
        return MIN_CHUNK_BYTES;
    }
    let target = (transferred_bytes as f64 / seconds * TARGET_CHUNK_TIME.as_secs_f64()) as u64;
    let stepped = target / CHUNK_STEP_BYTES * CHUNK_STEP_BYTES;
    stepped.clamp(MIN_CHUNK_BYTES, MAX_CHUNK_BYTES)
}

/// Throughput after warm-up. Bytes transferred during warm-up are excluded
/// from both the byte count and the time window.
pub fn steady_mbps(total_bytes: u64, warmup_bytes: u64, elapsed: Duration) -> Option<f64> {
    mbps(total_bytes.saturating_sub(warmup_bytes), elapsed)
}

/// Run one speed test with an automatically chosen nearby Speedtest.net server.
///
/// This function blocks until the test finishes, fails, or `cancel` is set.
/// Run it on a background thread.
#[cfg(windows)]
pub fn run(cancel: &AtomicBool, tx: &Sender<SpeedTestEvent>) {
    run_with_location(None, cancel, tx);
}

/// Run one speed test against a chosen Speedtest.net server, or an
/// automatically chosen server when `location` is `None`.
#[cfg(windows)]
pub fn run_with_location(
    location: Option<&SpeedLocation>,
    cancel: &AtomicBool,
    tx: &Sender<SpeedTestEvent>,
) {
    let outcome = match run_inner(location, cancel, tx) {
        Ok(_) if cancel.load(Ordering::Relaxed) => SpeedOutcome::Cancelled,
        Ok(result) => SpeedOutcome::Completed(result),
        Err(SpeedOutcome::Failed(message)) => SpeedOutcome::Failed(match location {
            Some(location) => format!(
                "Testing at {} failed. {message} Switch Location back to Auto (nearest) or run Find locations again.",
                location.label()
            ),
            None => message,
        }),
        Err(outcome) => outcome,
    };
    let _ = tx.send(SpeedTestEvent::Finished(outcome));
}

#[cfg(windows)]
fn run_inner(
    location: Option<&SpeedLocation>,
    cancel: &AtomicBool,
    tx: &Sender<SpeedTestEvent>,
) -> Result<SpeedTestResult, SpeedOutcome> {
    let selected = match location {
        Some(location) => location.clone(),
        None => choose_server(cancel)?,
    };
    let agent = build_agent()?;
    emit(tx, SpeedPhase::Latency, None, 0)?;
    let (latency_ms, jitter_ms) = measure_latency(&agent, &selected, cancel)?;
    let (download_mbps, download_bytes) = measure_download(&agent, &selected, cancel, tx)?;
    let (upload_mbps, upload_bytes) = measure_upload(&agent, &selected, cancel, tx)?;
    Ok(SpeedTestResult {
        download_mbps,
        upload_mbps,
        latency_ms,
        jitter_ms,
        server: selected.label(),
        download_bytes,
        upload_bytes,
    })
}

#[cfg(windows)]
fn base_builder() -> Result<ureq::AgentBuilder, String> {
    // ureq only uses native-tls when the agent gets an explicit connector.
    let tls = ureq::native_tls::TlsConnector::new()
        .map(Arc::new)
        .map_err(|error| format!("Could not start HTTPS for the speed test: {error}."))?;
    Ok(ureq::AgentBuilder::new().tls_connector(tls).redirects(0))
}

#[cfg(windows)]
fn build_agent() -> Result<ureq::Agent, SpeedOutcome> {
    Ok(base_builder()
        .map_err(SpeedOutcome::Failed)?
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(12))
        .timeout_write(Duration::from_secs(12))
        .timeout(Duration::from_secs(12))
        .build())
}

#[cfg(windows)]
fn build_probe_agent() -> Result<ureq::Agent, SpeedOutcome> {
    Ok(base_builder()
        .map_err(SpeedOutcome::Failed)?
        .timeout_connect(Duration::from_secs(1))
        .timeout_read(Duration::from_millis(1500))
        .timeout_write(Duration::from_millis(1000))
        .timeout(Duration::from_secs(2))
        .build())
}

#[cfg(windows)]
fn read_small_body(response: ureq::Response, limit: u64) -> String {
    let mut body = String::new();
    let _ = response.into_reader().take(limit).read_to_string(&mut body);
    body
}

#[cfg(windows)]
fn ureq_error_text(error: ureq::Error) -> String {
    match error {
        ureq::Error::Status(code, _) => match code {
            401 | 403 => format!(
                "Speedtest.net refused the speed test request (HTTP {code}). The public server may not allow speed tests right now."
            ),
            429 => "Speedtest.net is busy (HTTP 429). Wait a moment and try again.".to_string(),
            _ => format!(
                "Speedtest.net returned HTTP {code} for the speed test request. Try again later."
            ),
        },
        ureq::Error::Transport(error) => format!(
            "Could not reach the Speedtest.net server: {error}. Check your internet connection and try again."
        ),
    }
}

#[cfg(windows)]
fn map_ureq_error(error: ureq::Error) -> SpeedOutcome {
    SpeedOutcome::Failed(ureq_error_text(error))
}

#[cfg(windows)]
fn ensure_2xx(response: ureq::Response, label: &str) -> Result<ureq::Response, String> {
    let status = response.status();
    if (200..300).contains(&status) {
        Ok(response)
    } else {
        Err(format!(
            "Speedtest.net returned HTTP {status} for the {label}."
        ))
    }
}

#[cfg(windows)]
fn fetch_server_list_body(search: Option<&str>) -> Result<String, String> {
    let agent = base_builder()?
        .timeout_connect(Duration::from_secs(5))
        .timeout_read(Duration::from_secs(8))
        .timeout_write(Duration::from_secs(5))
        .timeout(Duration::from_secs(10))
        .build();
    let url = server_list_url(search);
    let response = agent
        .get(&url)
        .set("User-Agent", USER_AGENT)
        .set("Accept", "application/json")
        .call()
        .map_err(ureq_error_text)?;
    if !(200..300).contains(&response.status()) {
        return Err(format!(
            "Speedtest.net returned HTTP {} for the server list. Try again later.",
            response.status()
        ));
    }
    let mut body = String::new();
    response
        .into_reader()
        .take(MAX_SERVER_LIST_BYTES)
        .read_to_string(&mut body)
        .map_err(|error| format!("Could not read the Speedtest.net server list: {error}."))?;
    Ok(body)
}

/// Find nearby Speedtest.net test servers for this connection. Blocks briefly;
/// run it on a background thread after an explicit user action.
#[cfg(windows)]
pub fn discover_locations() -> Result<Vec<SpeedLocation>, String> {
    fetch_locations(None)
}

/// Search Speedtest.net test servers by city or country. Blocks briefly; run
/// it on a background thread after an explicit user action.
#[cfg(windows)]
pub fn search_locations(query: &str) -> Result<Vec<SpeedLocation>, String> {
    let query = clean_text(Some(query), MAX_SEARCH_CHARS);
    if query.is_empty() {
        return Err("Type a city or country to search.".to_string());
    }
    fetch_locations(Some(&query))
}

#[cfg(windows)]
fn fetch_locations(search: Option<&str>) -> Result<Vec<SpeedLocation>, String> {
    let query = clean_text(search, MAX_SEARCH_CHARS);
    let body = fetch_server_list_body(if query.is_empty() { None } else { Some(&query) })?;
    let mut locations = parse_servers(&body);
    if !query.is_empty() {
        rank_search_locations(&mut locations, &query);
    }
    if locations.is_empty() {
        if !query.is_empty() {
            return Err(format!(
                "Speedtest.net returned no HTTPS test servers for \"{query}\". Try another city or country."
            ));
        }
        return Err(
            "Speedtest.net returned no HTTPS test servers. Keep Auto (nearest) or try again."
                .to_string(),
        );
    }
    Ok(locations)
}

#[cfg(windows)]
fn choose_server(cancel: &AtomicBool) -> Result<SpeedLocation, SpeedOutcome> {
    check_cancel(cancel)?;
    let body = fetch_server_list_body(None).map_err(SpeedOutcome::Failed)?;
    check_cancel(cancel)?;
    let servers = parse_servers(&body);
    if servers.is_empty() {
        return Err(SpeedOutcome::Failed(
            "Speedtest.net returned no HTTPS test servers. Try again later.".to_string(),
        ));
    }
    let probe = build_probe_agent()?;
    for server in servers.iter().take(AUTO_CANDIDATES) {
        check_cancel(cancel)?;
        let result = probe
            .get(&latency_url(server))
            .set("User-Agent", USER_AGENT)
            .call();
        match result {
            Ok(response) => {
                let Ok(response) = ensure_2xx(response, "latency probe") else {
                    continue;
                };
                let _ = read_small_body(response, 256);
                return Ok(server.clone());
            }
            Err(_) => {
                check_cancel(cancel)?;
            }
        }
    }
    Err(SpeedOutcome::Failed(
        "Could not reach any Speedtest.net test server. Check your internet connection and try again."
            .to_string(),
    ))
}

#[cfg(windows)]
fn emit(
    tx: &Sender<SpeedTestEvent>,
    phase: SpeedPhase,
    current_mbps: Option<f64>,
    transferred_bytes: u64,
) -> Result<(), SpeedOutcome> {
    tx.send(SpeedTestEvent::Progress(SpeedTestProgress {
        phase,
        current_mbps,
        transferred_bytes,
    }))
    .map_err(|_| SpeedOutcome::Cancelled)
}

#[cfg(windows)]
fn check_cancel(cancel: &AtomicBool) -> Result<(), SpeedOutcome> {
    if cancel.load(Ordering::Relaxed) {
        Err(SpeedOutcome::Cancelled)
    } else {
        Ok(())
    }
}

#[cfg(windows)]
fn measure_latency(
    agent: &ureq::Agent,
    server: &SpeedLocation,
    cancel: &AtomicBool,
) -> Result<(f64, f64), SpeedOutcome> {
    check_cancel(cancel)?;
    // The warm-up request opens the TLS connection and is not counted.
    let warmup = agent
        .get(&latency_url(server))
        .set("User-Agent", USER_AGENT)
        .call()
        .map_err(map_ureq_error)?;
    let warmup = ensure_2xx(warmup, "latency test").map_err(SpeedOutcome::Failed)?;
    let _ = read_small_body(warmup, 256);

    let mut samples = Vec::with_capacity(LATENCY_SAMPLES);
    for _ in 0..LATENCY_SAMPLES {
        check_cancel(cancel)?;
        let started = Instant::now();
        let response = agent
            .get(&latency_url(server))
            .set("User-Agent", USER_AGENT)
            .call()
            .map_err(map_ureq_error)?;
        let elapsed = started.elapsed().as_secs_f64() * 1000.0;
        let response = ensure_2xx(response, "latency test").map_err(SpeedOutcome::Failed)?;
        samples.push(elapsed);
        let _ = read_small_body(response, 256);
    }
    let (latency_ms, jitter_ms) = latency_stats(&samples).ok_or_else(|| {
        SpeedOutcome::Failed("Speedtest.net returned no latency samples.".to_string())
    })?;
    Ok((latency_ms, jitter_ms))
}

#[cfg(windows)]
type StreamWorker = fn(
    &ureq::Agent,
    &SpeedLocation,
    u64,
    &AtomicBool,
    &AtomicU64,
    &mut Vec<u8>,
) -> Result<(), String>;

#[cfg(windows)]
fn measure_streams(
    agent: &ureq::Agent,
    server: &SpeedLocation,
    cancel: &AtomicBool,
    tx: &Sender<SpeedTestEvent>,
    phase: SpeedPhase,
    worker: StreamWorker,
) -> Result<(f64, u64), SpeedOutcome> {
    emit(tx, phase, None, 0)?;
    let started = Instant::now();
    let phase_length = match phase {
        SpeedPhase::Download => DOWNLOAD_PHASE,
        _ => UPLOAD_PHASE,
    };
    let deadline = started + phase_length;
    let warmup_at = started + WARMUP;
    let total = Arc::new(AtomicU64::new(0));
    let (error_tx, error_rx) = mpsc::channel::<String>();
    let mut warmup: Option<(Instant, u64)> = None;
    let mut last_emit = Instant::now();
    let mut worker_panicked = false;
    let direction = match phase {
        SpeedPhase::Download => "download",
        _ => "upload",
    };

    thread::scope(|scope| {
        let mut handles = Vec::with_capacity(STREAM_COUNT);
        for _ in 0..STREAM_COUNT {
            let agent = agent.clone();
            let total = Arc::clone(&total);
            let error_tx = error_tx.clone();
            handles.push(scope.spawn(move || {
                let mut chunk = MIN_CHUNK_BYTES;
                let mut last_request = Duration::ZERO;
                let mut scratch = Vec::new();
                loop {
                    if cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    let now = Instant::now();
                    if now >= deadline {
                        break;
                    }
                    // Do not start a request that would run past the phase end.
                    if !last_request.is_zero()
                        && deadline.saturating_duration_since(now) < last_request
                    {
                        break;
                    }
                    let request_started = Instant::now();
                    if let Err(message) =
                        worker(&agent, server, chunk, cancel, &total, &mut scratch)
                    {
                        if !cancel.load(Ordering::Relaxed) {
                            let _ = error_tx.send(message);
                            cancel.store(true, Ordering::Relaxed);
                        }
                        break;
                    }
                    last_request = request_started.elapsed();
                    chunk = next_chunk_bytes(chunk, last_request);
                }
            }));
        }
        while handles.iter().any(|handle| !handle.is_finished()) && !cancel.load(Ordering::Relaxed)
        {
            let now = Instant::now();
            if warmup.is_none() && now >= warmup_at {
                warmup = Some((now, total.load(Ordering::Relaxed)));
            }
            if last_emit.elapsed() >= Duration::from_millis(150) {
                let transferred = total.load(Ordering::Relaxed);
                let rate = warmup.and_then(|(baseline_at, baseline_bytes)| {
                    steady_mbps(transferred, baseline_bytes, now.duration_since(baseline_at))
                });
                if emit(tx, phase, rate, transferred).is_err() {
                    cancel.store(true, Ordering::Relaxed);
                    break;
                }
                last_emit = now;
            }
            thread::sleep(Duration::from_millis(50));
        }
        for handle in handles {
            if handle.join().is_err() {
                worker_panicked = true;
            }
        }
    });
    drop(error_tx);

    if let Some(message) = error_rx.try_iter().next() {
        return Err(SpeedOutcome::Failed(message));
    }
    if worker_panicked {
        return Err(SpeedOutcome::Failed(
            "The speed test worker stopped unexpectedly. Try again.".to_string(),
        ));
    }
    check_cancel(cancel)?;

    let Some((baseline_at, baseline_bytes)) = warmup else {
        return Err(SpeedOutcome::Failed(format!(
            "The {direction} test finished too quickly to measure."
        )));
    };
    let finish = Instant::now();
    let total_bytes = total.load(Ordering::Relaxed);
    let Some(rate) = steady_mbps(
        total_bytes,
        baseline_bytes,
        finish.duration_since(baseline_at),
    ) else {
        return Err(SpeedOutcome::Failed(format!(
            "The {direction} test finished too quickly to measure."
        )));
    };
    emit(tx, phase, Some(rate), total_bytes)?;
    Ok((rate, total_bytes))
}

#[cfg(windows)]
fn download_stream_once(
    agent: &ureq::Agent,
    server: &SpeedLocation,
    chunk_bytes: u64,
    cancel: &AtomicBool,
    total: &AtomicU64,
    scratch: &mut Vec<u8>,
) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        return Err("cancelled".to_string());
    }
    let response = agent
        .get(&download_url(server, chunk_bytes))
        .set("User-Agent", USER_AGENT)
        .call()
        .map_err(ureq_error_text)?;
    let response = ensure_2xx(response, "download test")?;
    let mut reader = response.into_reader();
    if scratch.len() < READ_BUFFER_BYTES {
        scratch.resize(READ_BUFFER_BYTES, 0);
    }
    let mut read_total = 0u64;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err("cancelled".to_string());
        }
        let count = reader
            .read(&mut scratch[..READ_BUFFER_BYTES])
            .map_err(|error| format!("The download test stopped early: {error}."))?;
        if count == 0 {
            break;
        }
        total.fetch_add(count as u64, Ordering::Relaxed);
        read_total = read_total.saturating_add(count as u64);
    }
    if read_total != chunk_bytes {
        return Err(format!(
            "Speedtest.net sent {read_total} of {chunk_bytes} bytes for the download test."
        ));
    }
    Ok(())
}

#[cfg(windows)]
fn upload_stream_once(
    agent: &ureq::Agent,
    server: &SpeedLocation,
    chunk_bytes: u64,
    cancel: &AtomicBool,
    total: &AtomicU64,
    scratch: &mut Vec<u8>,
) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        return Err("cancelled".to_string());
    }
    let size = usize::try_from(chunk_bytes)
        .map_err(|_| "The upload test request size is too large.".to_string())?;
    if scratch.len() < size {
        scratch.resize(size, b'0');
    }
    let response = agent
        .post(&upload_url(server))
        .set("User-Agent", USER_AGENT)
        .set("Content-Type", "application/octet-stream")
        .send_bytes(&scratch[..size])
        .map_err(ureq_error_text)?;
    let response = ensure_2xx(response, "upload test")?;
    let body = read_small_body(response, 256);
    validate_upload_response(&body, chunk_bytes)?;
    if cancel.load(Ordering::Relaxed) {
        return Err("cancelled".to_string());
    }
    total.fetch_add(chunk_bytes, Ordering::Relaxed);
    Ok(())
}

#[cfg(windows)]
fn measure_download(
    agent: &ureq::Agent,
    server: &SpeedLocation,
    cancel: &AtomicBool,
    tx: &Sender<SpeedTestEvent>,
) -> Result<(f64, u64), SpeedOutcome> {
    measure_streams(
        agent,
        server,
        cancel,
        tx,
        SpeedPhase::Download,
        download_stream_once,
    )
}

#[cfg(windows)]
fn measure_upload(
    agent: &ureq::Agent,
    server: &SpeedLocation,
    cancel: &AtomicBool,
    tx: &Sender<SpeedTestEvent>,
) -> Result<(f64, u64), SpeedOutcome> {
    measure_streams(
        agent,
        server,
        cancel,
        tx,
        SpeedPhase::Upload,
        upload_stream_once,
    )
}

/// Maximum favorite servers kept in the saved profile.
pub const MAX_FAVORITE_SERVERS: usize = 20;
/// Maximum speed test history rows kept on disk.
pub const MAX_HISTORY_ENTRIES: usize = 100;
const MAX_HISTORY_SERVER_CHARS: usize = 200;

/// Clean one server from saved data. Returns `None` when the host is not a
/// plain `host:port` value with an HTTPS-capable hostname.
pub fn sanitize_location(location: &SpeedLocation) -> Option<SpeedLocation> {
    let host = clean_text(Some(&location.host), 260);
    if !valid_server_host(&host) {
        return None;
    }
    let mut id = clean_text(Some(&location.id), 64);
    if id.is_empty() {
        id = host.clone();
    }
    Some(SpeedLocation {
        id,
        name: clean_text(Some(&location.name), MAX_TEXT_CHARS),
        country: clean_text(Some(&location.country), MAX_TEXT_CHARS),
        sponsor: clean_text(Some(&location.sponsor), MAX_TEXT_CHARS),
        host,
    })
}

/// Keep valid favorite servers, remove duplicates by id or host, and cap at
/// `MAX_FAVORITE_SERVERS`.
pub fn sanitize_favorite_servers(locations: Vec<SpeedLocation>) -> Vec<SpeedLocation> {
    let mut kept: Vec<SpeedLocation> = Vec::new();
    for location in locations {
        let Some(clean) = sanitize_location(&location) else {
            continue;
        };
        if kept.len() >= MAX_FAVORITE_SERVERS {
            break;
        }
        if kept
            .iter()
            .any(|existing| existing.id == clean.id || existing.host == clean.host)
        {
            continue;
        }
        kept.push(clean);
    }
    kept
}

/// One saved speed test result, stored locally in `speedtest-history.json`.
#[derive(Clone, Debug, PartialEq)]
pub struct SpeedTestHistoryEntry {
    /// Unix time in seconds (UTC).
    pub timestamp: u64,
    pub download_mbps: f64,
    pub upload_mbps: f64,
    pub latency_ms: f64,
    pub jitter_ms: f64,
    pub server: String,
}

impl SpeedTestHistoryEntry {
    pub fn from_result(timestamp: u64, result: &SpeedTestResult) -> Self {
        Self {
            timestamp,
            download_mbps: result.download_mbps,
            upload_mbps: result.upload_mbps,
            latency_ms: result.latency_ms,
            jitter_ms: result.jitter_ms,
            server: clean_text(Some(&result.server), MAX_HISTORY_SERVER_CHARS),
        }
    }

    fn sanitized(&self) -> Option<Self> {
        let valid_number = |value: f64| value.is_finite() && value >= 0.0;
        if !valid_number(self.download_mbps)
            || !valid_number(self.upload_mbps)
            || !valid_number(self.latency_ms)
            || !valid_number(self.jitter_ms)
        {
            return None;
        }
        Some(Self {
            timestamp: self.timestamp,
            download_mbps: self.download_mbps,
            upload_mbps: self.upload_mbps,
            latency_ms: self.latency_ms,
            jitter_ms: self.jitter_ms,
            server: clean_text(Some(&self.server), MAX_HISTORY_SERVER_CHARS),
        })
    }
}

/// Keep valid rows, newest first, capped at `MAX_HISTORY_ENTRIES`.
pub fn sanitize_history(entries: Vec<SpeedTestHistoryEntry>) -> Vec<SpeedTestHistoryEntry> {
    let mut rows: Vec<SpeedTestHistoryEntry> = entries
        .into_iter()
        .filter_map(|entry| entry.sanitized())
        .collect();
    rows.sort_by(|a, b| b.timestamp.cmp(&a.timestamp));
    rows.truncate(MAX_HISTORY_ENTRIES);
    rows
}

fn history_json(entry: &SpeedTestHistoryEntry) -> serde_json::Value {
    serde_json::json!({
        "timestamp": entry.timestamp,
        "download_mbps": entry.download_mbps,
        "upload_mbps": entry.upload_mbps,
        "latency_ms": entry.latency_ms,
        "jitter_ms": entry.jitter_ms,
        "server": entry.server,
    })
}

/// Serialize speed test history as a JSON array, newest first.
pub fn encode_history(entries: &[SpeedTestHistoryEntry]) -> String {
    let rows: Vec<serde_json::Value> = entries.iter().map(history_json).collect();
    let mut text = serde_json::to_string_pretty(&rows).unwrap_or_else(|_| "[]".to_string());
    text.push('\n');
    text
}

/// Parse saved history JSON. Returns `None` when the file is not a JSON array.
pub fn parse_history(text: &str) -> Option<Vec<SpeedTestHistoryEntry>> {
    let value: serde_json::Value =
        serde_json::from_str(text.trim().trim_start_matches('\u{feff}')).ok()?;
    let items = value.as_array()?;
    let mut rows = Vec::new();
    for item in items {
        let Some(object) = item.as_object() else {
            continue;
        };
        let timestamp = object.get("timestamp").and_then(|value| value.as_u64());
        let number = |name: &str| object.get(name).and_then(|value| value.as_f64());
        let (Some(timestamp), Some(download), Some(upload), Some(latency), Some(jitter)) = (
            timestamp,
            number("download_mbps"),
            number("upload_mbps"),
            number("latency_ms"),
            number("jitter_ms"),
        ) else {
            continue;
        };
        let server = object
            .get("server")
            .and_then(|value| value.as_str())
            .unwrap_or("");
        rows.push(SpeedTestHistoryEntry {
            timestamp,
            download_mbps: download,
            upload_mbps: upload,
            latency_ms: latency,
            jitter_ms: jitter,
            server: server.to_string(),
        });
    }
    Some(sanitize_history(rows))
}

/// Local path for saved Speedtest history.
#[cfg(windows)]
pub fn default_history_path() -> Result<std::path::PathBuf, String> {
    crate::winutil::local_app_data_dir()
        .map(|base| base.join("Ferrite").join("speedtest-history.json"))
        .ok_or_else(|| "Could not find the local app data folder for Speedtest history.".to_string())
}

/// Load saved Speedtest history. A missing file means no saved tests.
pub fn load_history(path: &std::path::Path) -> Result<Vec<SpeedTestHistoryEntry>, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => parse_history(&text).ok_or_else(|| {
            format!(
                "The saved Speedtest history in {} could not be read. New tests will start a new history.",
                path.display()
            )
        }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(format!(
            "Could not read the saved Speedtest history in {}: {error}",
            path.display()
        )),
    }
}

/// Save Speedtest history, replacing the previous file.
pub fn save_history(
    path: &std::path::Path,
    entries: &[SpeedTestHistoryEntry],
) -> Result<(), String> {
    let clean = sanitize_history(entries.to_vec());
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| {
            format!(
                "Could not create the folder for Speedtest history ({}): {error}",
                parent.display()
            )
        })?;
    }
    let temp = path.with_extension(format!("json.{}.tmp", std::process::id()));
    if let Err(error) = std::fs::write(&temp, encode_history(&clean)) {
        let _ = std::fs::remove_file(&temp);
        return Err(format!(
            "Could not write Speedtest history to {}: {error}",
            temp.display()
        ));
    }
    std::fs::rename(&temp, path).map_err(|error| {
        let _ = std::fs::remove_file(&temp);
        format!(
            "Could not update Speedtest history in {}: {error}",
            path.display()
        )
    })
}

fn csv_field(text: &str) -> String {
    // Stop spreadsheet apps from treating a text cell as a formula.
    let trimmed = text.trim_start();
    let guarded = if trimmed.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        format!("'{text}")
    } else {
        text.to_string()
    };
    format!("\"{}\"", guarded.replace('"', "\"\""))
}

/// CSV export of speed test history, newest first, with a formula-injection
/// guard on the server text cell.
pub fn history_csv(entries: &[SpeedTestHistoryEntry]) -> String {
    let rows = sanitize_history(entries.to_vec());
    let mut out = String::from(
        "timestamp_utc,download_mbps,upload_mbps,latency_ms,jitter_ms,server\r\n",
    );
    for entry in rows {
        out.push_str(&format!(
            "{},{:.2},{:.2},{:.2},{:.2},{}\r\n",
            crate::util::display_timestamp_for_secs(entry.timestamp),
            entry.download_mbps,
            entry.upload_mbps,
            entry.latency_ms,
            entry.jitter_ms,
            csv_field(&entry.server)
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_server() -> SpeedLocation {
        SpeedLocation {
            id: "30791".to_string(),
            name: "Lancaster, PA".to_string(),
            country: "United States".to_string(),
            sponsor: "Lancaster-Lebanon IU13".to_string(),
            host: "speed.example.test:8080".to_string(),
        }
    }

    #[test]
    fn builds_speedtest_server_endpoint_urls() {
        let server = sample_server();
        assert_eq!(
            latency_url(&server),
            "https://speed.example.test:8080/speedtest/latency.txt"
        );
        assert_eq!(
            download_url(&server, 8_000_000),
            "https://speed.example.test:8080/speedtest/download?size=8000000"
        );
        assert_eq!(
            upload_url(&server),
            "https://speed.example.test:8080/speedtest/upload.php"
        );
        assert_eq!(
            SERVER_LIST_URL,
            "https://www.speedtest.net/api/js/servers?engine=js"
        );
    }

    #[test]
    fn builds_nearby_and_search_server_list_urls() {
        assert_eq!(server_list_url(None), SERVER_LIST_URL);
        assert_eq!(server_list_url(Some("  ")), SERVER_LIST_URL);
        assert_eq!(
            server_list_url(Some("  New   York ")),
            "https://www.speedtest.net/api/js/servers?engine=js&search=New%20York"
        );
        assert_eq!(
            server_list_url(Some("日本")),
            "https://www.speedtest.net/api/js/servers?engine=js&search=%E6%97%A5%E6%9C%AC"
        );
        assert_eq!(
            server_list_url(Some("a&b=c?d/e")),
            "https://www.speedtest.net/api/js/servers?engine=js&search=a%26b%3Dc%3Fd%2Fe"
        );
        let long = "a".repeat(100);
        let url = server_list_url(Some(&long));
        let query = url.split("&search=").nth(1).expect("search query");
        assert_eq!(query.len(), MAX_SEARCH_CHARS);
        assert!(query.bytes().all(|byte| byte == b'a'));
    }

    #[test]
    fn uses_standard_transfer_phase_lengths() {
        assert_eq!(DOWNLOAD_PHASE, Duration::from_secs(13));
        assert_eq!(UPLOAD_PHASE, Duration::from_secs(11));
    }

    #[test]
    fn validates_server_hosts_and_ports() {
        assert!(valid_server_host("speed.example.test:8080"));
        assert!(valid_server_host("192.0.2.10:8080"));
        assert!(valid_server_host("a-b.example.test:443"));
        assert!(!valid_server_host(""));
        assert!(!valid_server_host("speed.example.test"));
        assert!(!valid_server_host("speed.example.test:0"));
        assert!(!valid_server_host("speed.example.test:99999"));
        assert!(!valid_server_host("https://speed.example.test:8080"));
        assert!(!valid_server_host("bad host:8080"));
        assert!(!valid_server_host("speed..example.test:8080"));
        assert!(!valid_server_host("-bad.example.test:8080"));
        assert!(!valid_server_host("user@speed.example.test:8080"));
    }

    #[test]
    fn parses_sorts_and_filters_speedtest_servers() {
        let json = r#"[
            {"id": 2, "name": " Beta Town ", "country": "BB", "sponsor": "Sponsor B", "host": "beta.example.test:8080", "https_functional": 1, "distance": 20},
            {"id": "1", "name": "Alpha City", "country": "AA", "sponsor": "Sponsor A", "host": "alpha.example.test:8080", "https_functional": true, "distance": 5},
            {"id": "3", "name": "No HTTPS", "sponsor": "X", "host": "plain.example.test:8080", "https_functional": 0, "distance": 1},
            {"id": "4", "name": "Bad Host", "sponsor": "X", "host": "https://bad.example.test:8080", "https_functional": 1, "distance": 2},
            {"id": "5", "name": "Duplicate", "sponsor": "X", "host": "alpha.example.test:8080", "https_functional": 1, "distance": 3},
            {"id": "6", "name": "No Flag", "sponsor": "X", "host": "gone.example.test:8080", "distance": 4}
        ]"#;
        let servers = parse_servers(json);
        assert_eq!(servers.len(), 2);
        assert_eq!(servers[0].id, "1");
        assert_eq!(servers[0].name, "Alpha City");
        assert_eq!(servers[0].country, "AA");
        assert_eq!(servers[0].label(), "Alpha City, AA (Sponsor A)");
        assert_eq!(servers[1].id, "2");
        assert_eq!(servers[1].name, "Beta Town");
        assert_eq!(servers[1].label(), "Beta Town, BB (Sponsor B)");
        assert!(parse_servers("not json").is_empty());
        assert!(parse_servers("{}").is_empty());
    }

    #[test]
    fn ranks_country_matches_before_sponsor_matches() {
        let json = r#"[
            {"id": "br", "name": "Itaquaquecetuba", "country": "Brazil", "sponsor": "JAPANET TELECOM", "host": "br.example.test:8080", "https_functional": 1, "distance": 1},
            {"id": "jp", "name": "Sapporo", "country": "Japan", "sponsor": "OneProvider", "host": "jp.example.test:8080", "https_functional": 1, "distance": 20},
            {"id": "jp2", "name": "Osaka", "country": "Japan", "sponsor": "Sponsor", "host": "jp2.example.test:8080", "https_functional": 1, "distance": 30}
        ]"#;
        let mut locations = parse_servers(json);
        rank_search_locations(&mut locations, "japan");
        assert_eq!(locations[0].id, "jp");
        assert_eq!(locations[1].id, "jp2");
        assert_eq!(locations[2].id, "br");
        assert!(locations[0].matches_query("JAPAN"));
        assert!(locations[0].matches_query("sapporo"));
        assert!(locations[0].matches_query("oneprovider"));
        assert!(!locations[0].matches_query("Brazil"));
        assert!(locations[0].matches_query("  "));
    }

    #[test]
    fn caps_server_list_and_rejects_duplicate_ids() {
        let items: Vec<serde_json::Value> = (0..25)
            .map(|index| {
                serde_json::json!({
                    "id": index.to_string(),
                    "name": format!("City {index}"),
                    "sponsor": "Sponsor",
                    "host": format!("speed{index}.example.test:8080"),
                    "https_functional": 1,
                    "distance": index
                })
            })
            .collect();
        let servers = parse_servers(&serde_json::Value::Array(items).to_string());
        assert_eq!(servers.len(), MAX_SERVERS);
        let duplicate_ids = r#"[
            {"id": "same", "name": "First", "sponsor": "A", "host": "one.example.test:8080", "https_functional": 1},
            {"id": "same", "name": "Second", "sponsor": "B", "host": "two.example.test:8080", "https_functional": 1}
        ]"#;
        let servers = parse_servers(duplicate_ids);
        assert_eq!(servers.len(), 1);
        assert_eq!(servers[0].name, "First");
    }

    #[test]
    fn validates_upload_response_size() {
        assert!(validate_upload_response("size=144\n", 144).is_ok());
        assert!(validate_upload_response("size=143\n", 144).is_err());
        assert!(validate_upload_response("", 144).is_err());
        assert!(validate_upload_response("ok", 144).is_err());
    }

    #[test]
    fn server_labels_fall_back_when_fields_are_missing() {
        let mut server = sample_server();
        assert_eq!(
            server.label(),
            "Lancaster, PA, United States (Lancaster-Lebanon IU13)"
        );
        server.sponsor.clear();
        assert_eq!(server.label(), "Lancaster, PA, United States");
        server.country.clear();
        assert_eq!(server.label(), "Lancaster, PA");
        server.name.clear();
        server.sponsor = "Sponsor".to_string();
        assert_eq!(server.label(), "Sponsor");
        server.sponsor.clear();
        assert_eq!(server.label(), "speed.example.test:8080");
    }

    #[test]
    fn parses_upload_size_response_safely() {
        assert_eq!(parse_upload_size("size=1000000\n"), Some(1_000_000));
        assert_eq!(parse_upload_size("noise\nsize=144\n"), Some(144));
        assert_eq!(parse_upload_size(""), None);
        assert_eq!(parse_upload_size("size=abc\n"), None);
    }

    #[test]
    fn keeps_server_text_bounded() {
        let long_name = "A".repeat(500);
        let json = format!(
            r#"[{{"id": "1", "name": "{long_name}", "sponsor": "  Sponsor  Name ", "host": "speed.example.test:8080", "https_functional": 1}}]"#
        );
        let servers = parse_servers(&json);
        assert_eq!(servers.len(), 1);
        assert_eq!(servers[0].name.chars().count(), MAX_TEXT_CHARS);
        assert_eq!(servers[0].sponsor, "Sponsor Name");
    }

    #[test]
    fn chooses_adaptive_chunk_sizes_within_bounds() {
        // 100 kB in 1 ms is 100 MB/s; half a second would be 50 MB, capped at 25 MB.
        assert_eq!(
            next_chunk_bytes(100_000, Duration::from_millis(1)),
            MAX_CHUNK_BYTES
        );
        // 100 kB/s for half a second is 50 kB, raised to the 100 kB minimum.
        assert_eq!(
            next_chunk_bytes(100_000, Duration::from_secs(1)),
            MIN_CHUNK_BYTES
        );
        // 2 MB/s for half a second is 1 MB.
        assert_eq!(
            next_chunk_bytes(1_000_000, Duration::from_millis(500)),
            1_000_000
        );
        assert_eq!(next_chunk_bytes(100_000, Duration::ZERO), MIN_CHUNK_BYTES);
        assert_eq!(next_chunk_bytes(0, Duration::from_secs(1)), MIN_CHUNK_BYTES);
    }

    #[test]
    fn excludes_warmup_bytes_from_steady_rate() {
        // 15 MB total minus 5 MB warm-up = 10 MB over 0.8 s = 100 Mbps.
        let rate = steady_mbps(15_000_000, 5_000_000, Duration::from_millis(800)).expect("rate");
        assert!((rate - 100.0).abs() < 0.0001);
        assert!(steady_mbps(5_000_000, 5_000_000, Duration::from_secs(1)).is_none());
    }

    #[test]
    fn converts_bytes_and_time_to_mbps() {
        let rate = mbps(1_250_000, Duration::from_millis(100)).expect("rate");
        assert!((rate - 100.0).abs() < 0.0001);
        assert!(mbps(0, Duration::from_secs(1)).is_none());
        assert!(mbps(1, Duration::ZERO).is_none());
    }

    #[test]
    fn computes_median_latency_and_consecutive_jitter() {
        // Consecutive changes: 10, 20, 10 -> average 13.333 ms.
        let (median, jitter) = latency_stats(&[40.0, 30.0, 50.0, 40.0]).expect("stats");
        assert!((median - 40.0).abs() < 0.0001);
        assert!((jitter - 13.333333).abs() < 0.001);
        let (median, jitter) = latency_stats(&[20.0, 40.0]).expect("stats");
        assert!((median - 30.0).abs() < 0.0001);
        assert!((jitter - 20.0).abs() < 0.0001);
        let (median, jitter) = latency_stats(&[12.5]).expect("stats");
        assert!((median - 12.5).abs() < 0.0001);
        assert_eq!(jitter, 0.0);
        assert!(latency_stats(&[]).is_none());
    }

    fn sample_result() -> SpeedTestResult {
        SpeedTestResult {
            download_mbps: 240.5,
            upload_mbps: 31.25,
            latency_ms: 14.0,
            jitter_ms: 2.5,
            server: "Alpha City, AA (Sponsor A)".to_string(),
            download_bytes: 100_000_000,
            upload_bytes: 20_000_000,
        }
    }

    #[test]
    fn sanitizes_favorite_servers_and_caps_them() {
        let good = sample_server();
        let mut bad = sample_server();
        bad.id = "bad".to_string();
        bad.host = "http://evil.test".to_string();
        let mut dupe = sample_server();
        dupe.id = "other".to_string();
        dupe.host = good.host.clone();
        let many: Vec<SpeedLocation> = (0..30)
            .map(|index| SpeedLocation {
                id: format!("id{index}"),
                name: format!("City {index}"),
                country: "AA".to_string(),
                sponsor: "Sponsor".to_string(),
                host: format!("speed{index}.example.test:8080"),
            })
            .collect();
        let kept = sanitize_favorite_servers(vec![good.clone(), bad, dupe]);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].id, good.id);
        assert_eq!(sanitize_favorite_servers(many).len(), MAX_FAVORITE_SERVERS);
        let mut blank_id = good.clone();
        blank_id.id.clear();
        assert_eq!(sanitize_location(&blank_id).expect("location").id, good.host);
    }

    #[test]
    fn history_sanitizes_sorts_and_round_trips() {
        let result = sample_result();
        let first = SpeedTestHistoryEntry::from_result(100, &result);
        let second = SpeedTestHistoryEntry::from_result(300, &result);
        let mut invalid = SpeedTestHistoryEntry::from_result(200, &result);
        invalid.download_mbps = f64::NAN;
        let rows = sanitize_history(vec![first.clone(), invalid, second.clone()]);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].timestamp, 300);
        assert_eq!(rows[1].timestamp, 100);
        let parsed = parse_history(&encode_history(&rows)).expect("history");
        assert_eq!(parsed, rows);
        assert_eq!(parse_history("not json"), None);
        assert_eq!(parse_history("{}"), None);
        assert_eq!(parse_history("[]"), Some(Vec::new()));
        let many: Vec<SpeedTestHistoryEntry> = (0..150)
            .map(|index| SpeedTestHistoryEntry::from_result(index, &result))
            .collect();
        let capped = sanitize_history(many);
        assert_eq!(capped.len(), MAX_HISTORY_ENTRIES);
        assert_eq!(capped[0].timestamp, 149);
    }

    #[test]
    fn history_csv_quotes_and_guards_server_text() {
        let result = sample_result();
        let mut entry = SpeedTestHistoryEntry::from_result(1_797_780_645, &result);
        entry.server = "=HYPERLINK(\"http://evil.test\",\"click\")".to_string();
        let csv = history_csv(&[entry.clone()]);
        assert!(csv.starts_with("timestamp_utc,download_mbps,upload_mbps,latency_ms,jitter_ms,server\r\n"));
        assert!(csv.contains("2026-12-20 15:30:45 UTC"));
        assert!(csv.contains("\"'=HYPERLINK(\"\"http://evil.test\"\",\"\"click\"\")\""));
        entry.server = "Alpha, \"Best\" Server".to_string();
        let csv = history_csv(&[entry]);
        assert!(csv.contains("\"Alpha, \"\"Best\"\" Server\""));
    }

    #[cfg(windows)]
    #[test]
    fn history_load_missing_is_empty_and_save_round_trips() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "ferrite-speedtest-history-test-{}-{stamp}",
            std::process::id()
        ));
        let path = dir.join("Ferrite").join("speedtest-history.json");
        assert_eq!(load_history(&path), Ok(Vec::new()));
        let rows = vec![SpeedTestHistoryEntry::from_result(42, &sample_result())];
        assert_eq!(save_history(&path, &rows), Ok(()));
        assert_eq!(load_history(&path), Ok(rows));
        std::fs::write(&path, "not json").expect("write corrupt history");
        assert!(load_history(&path).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn formats_speeds_with_sensible_precision() {
        assert_eq!(format_speed(0.0), "0.00 Mbps");
        assert_eq!(format_speed(9.876), "9.88 Mbps");
        assert_eq!(format_speed(42.34), "42.3 Mbps");
        assert_eq!(format_speed(f64::NAN), "—");
        assert_eq!(format_speed(-1.0), "—");
    }
}
