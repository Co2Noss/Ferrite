//! Internet speed test against Cloudflare's public speed test endpoints.
//!
//! The test runs only when the user starts it. It sends HTTPS requests to
//! `speed.cloudflare.com` only: empty download requests for latency, download
//! requests of growing sizes, and upload requests of growing sizes. No account,
//! API key, or third-party tool is used, and nothing is sent anywhere else.

use std::time::Duration;

#[cfg(windows)]
use std::io::Read;
#[cfg(windows)]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(windows)]
use std::sync::mpsc::Sender;
#[cfg(windows)]
use std::sync::Arc;
#[cfg(windows)]
use std::time::Instant;

pub const DOWNLOAD_URL: &str = "https://speed.cloudflare.com/__down";
pub const UPLOAD_URL: &str = "https://speed.cloudflare.com/__up";

/// Number of idle latency samples used for the median.
pub const LATENCY_SAMPLES: usize = 5;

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
    /// Median idle round-trip time to Cloudflare, in milliseconds.
    pub latency_ms: f64,
    /// Average change between consecutive idle latency samples, in milliseconds.
    pub jitter_ms: f64,
    /// Test server label, for example `Cloudflare (PIT)`.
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

/// Download endpoint for a response body of `bytes` bytes.
pub fn download_url(bytes: u64) -> String {
    format!("{DOWNLOAD_URL}?bytes={bytes}")
}

/// Upload endpoint for a request body of `bytes` bytes.
pub fn upload_url(bytes: u64) -> String {
    format!("{UPLOAD_URL}?bytes={bytes}")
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

/// Friendly server label from Cloudflare's `colo` response header.
pub fn server_label(colo: Option<&str>) -> String {
    let Some(colo) = colo else {
        return "Cloudflare".to_string();
    };
    let trimmed = colo.trim();
    if trimmed.is_empty()
        || trimmed.len() > 8
        || !trimmed.bytes().all(|byte| byte.is_ascii_alphanumeric())
    {
        return "Cloudflare".to_string();
    }
    format!("Cloudflare ({})", trimmed.to_ascii_uppercase())
}

#[cfg(windows)]
const MIN_STAGE: Duration = Duration::from_millis(1500);
#[cfg(windows)]
const MAX_PHASE: Duration = Duration::from_secs(10);
#[cfg(windows)]
const READ_BUFFER_BYTES: usize = 64 * 1024;
/// Growing download sizes in bytes, matching Cloudflare's own speed test steps
/// (100 kB, 1 MB, 10 MB, 25 MB). The loop stops once a request takes at least
/// `MIN_STAGE`, so slow connections transfer only the first small size. Some
/// other sizes can be rejected by the public endpoint with HTTP 403.
#[cfg(windows)]
const DOWNLOAD_SIZES: [u64; 4] = [100_000, 1_000_000, 10_000_000, 25_000_000];
/// Growing upload sizes in bytes, with the same stopping rule.
#[cfg(windows)]
const UPLOAD_SIZES: [u64; 4] = [100_000, 1_000_000, 10_000_000, 25_000_000];

/// Run one speed test and report progress and the final outcome on `tx`.
///
/// This function blocks until the test finishes, fails, or `cancel` is set.
/// Run it on a background thread.
#[cfg(windows)]
pub fn run(cancel: &AtomicBool, tx: &Sender<SpeedTestEvent>) {
    let outcome = match run_inner(cancel, tx) {
        Ok(_) if cancel.load(Ordering::Relaxed) => SpeedOutcome::Cancelled,
        Ok(result) => SpeedOutcome::Completed(result),
        Err(outcome) => outcome,
    };
    let _ = tx.send(SpeedTestEvent::Finished(outcome));
}

#[cfg(windows)]
fn run_inner(
    cancel: &AtomicBool,
    tx: &Sender<SpeedTestEvent>,
) -> Result<SpeedTestResult, SpeedOutcome> {
    let agent = build_agent()?;
    emit(tx, SpeedPhase::Latency, None, 0)?;
    let (latency_ms, jitter_ms, server) = measure_latency(&agent, cancel)?;
    let (download_mbps, download_bytes) = measure_download(&agent, cancel, tx)?;
    let (upload_mbps, upload_bytes) = measure_upload(&agent, cancel, tx)?;
    Ok(SpeedTestResult {
        download_mbps,
        upload_mbps,
        latency_ms,
        jitter_ms,
        server,
        download_bytes,
        upload_bytes,
    })
}

#[cfg(windows)]
fn build_agent() -> Result<ureq::Agent, SpeedOutcome> {
    // ureq only uses native-tls when the agent gets an explicit connector.
    let tls = ureq::native_tls::TlsConnector::new()
        .map(Arc::new)
        .map_err(|error| {
            SpeedOutcome::Failed(format!("Could not start HTTPS for the speed test: {error}."))
        })?;
    Ok(ureq::AgentBuilder::new()
        .tls_connector(tls)
        .redirects(0)
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(20))
        .timeout_write(Duration::from_secs(20))
        .build())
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
fn map_ureq_error(error: ureq::Error) -> SpeedOutcome {
    match error {
        ureq::Error::Status(code, _) => {
            let message = match code {
                401 | 403 => format!(
                    "Cloudflare refused the speed test request (HTTP {code}). The public speed test service may not be available for this network right now."
                ),
                429 => "Cloudflare's speed test service is busy (HTTP 429). Wait a moment and try again."
                    .to_string(),
                _ => format!(
                    "Cloudflare returned HTTP {code} for the speed test request. Try again later."
                ),
            };
            SpeedOutcome::Failed(message)
        }
        ureq::Error::Transport(error) => SpeedOutcome::Failed(format!(
            "Could not reach Cloudflare's speed test service: {error}. Check your internet connection and try again."
        )),
    }
}

#[cfg(windows)]
fn measure_latency(
    agent: &ureq::Agent,
    cancel: &AtomicBool,
) -> Result<(f64, f64, String), SpeedOutcome> {
    check_cancel(cancel)?;
    // The warm-up request opens the TLS connection and is not counted.
    let warmup = agent
        .get(&download_url(0))
        .call()
        .map_err(map_ureq_error)?;
    let colo = warmup.header("colo").map(str::to_string);
    let mut scratch = [0u8; 64];
    let mut warmup_reader = warmup.into_reader();
    let _ = warmup_reader.read(&mut scratch);

    let mut samples = Vec::with_capacity(LATENCY_SAMPLES);
    for _ in 0..LATENCY_SAMPLES {
        check_cancel(cancel)?;
        let started = Instant::now();
        let response = agent
            .get(&download_url(0))
            .call()
            .map_err(map_ureq_error)?;
        samples.push(started.elapsed().as_secs_f64() * 1000.0);
        let mut reader = response.into_reader();
        let _ = reader.read(&mut scratch);
    }
    let (latency_ms, jitter_ms) = latency_stats(&samples).ok_or_else(|| {
        SpeedOutcome::Failed("Cloudflare returned no latency samples.".to_string())
    })?;
    Ok((latency_ms, jitter_ms, server_label(colo.as_deref())))
}

#[cfg(windows)]
fn measure_download(
    agent: &ureq::Agent,
    cancel: &AtomicBool,
    tx: &Sender<SpeedTestEvent>,
) -> Result<(f64, u64), SpeedOutcome> {
    emit(tx, SpeedPhase::Download, None, 0)?;
    let phase_started = Instant::now();
    let mut total_bytes = 0u64;
    let mut last_rate = None;
    let mut buffer = vec![0u8; READ_BUFFER_BYTES];

    for &size in &DOWNLOAD_SIZES {
        check_cancel(cancel)?;
        let started = Instant::now();
        let response = match agent.get(&download_url(size)).call() {
            Ok(response) => response,
            // Cloudflare can reject a larger test size with HTTP 403. Keep the
            // earlier completed sizes instead of failing the whole test.
            Err(ureq::Error::Status(403, _)) if last_rate.is_some() => {
                check_cancel(cancel)?;
                break;
            }
            Err(error) => {
                check_cancel(cancel)?;
                return Err(map_ureq_error(error));
            }
        };
        let mut reader = response.into_reader();
        let mut read_total = 0u64;
        let mut last_emit = Instant::now();
        loop {
            check_cancel(cancel)?;
            let count = match reader.read(&mut buffer) {
                Ok(count) => count,
                Err(error) => {
                    check_cancel(cancel)?;
                    return Err(SpeedOutcome::Failed(format!(
                        "The download test stopped early: {error}."
                    )));
                }
            };
            if count == 0 {
                break;
            }
            read_total = read_total.saturating_add(count as u64);
            if last_emit.elapsed() >= Duration::from_millis(150) {
                let rate = mbps(read_total, started.elapsed());
                emit(
                    tx,
                    SpeedPhase::Download,
                    rate,
                    total_bytes.saturating_add(read_total),
                )?;
                last_emit = Instant::now();
            }
        }
        let elapsed = started.elapsed();
        check_cancel(cancel)?;
        if read_total != size {
            return Err(SpeedOutcome::Failed(format!(
                "Cloudflare sent {read_total} of {size} bytes for the download test."
            )));
        }
        let Some(rate) = mbps(read_total, elapsed) else {
            return Err(SpeedOutcome::Failed(
                "The download test finished too quickly to measure.".to_string(),
            ));
        };
        last_rate = Some(rate);
        total_bytes = total_bytes.saturating_add(read_total);
        emit(tx, SpeedPhase::Download, Some(rate), total_bytes)?;
        if elapsed >= MIN_STAGE || phase_started.elapsed() >= MAX_PHASE {
            break;
        }
    }

    check_cancel(cancel)?;
    let Some(rate) = last_rate else {
        return Err(SpeedOutcome::Failed(
            "The download test did not finish.".to_string(),
        ));
    };
    Ok((rate, total_bytes))
}

#[cfg(windows)]
fn measure_upload(
    agent: &ureq::Agent,
    cancel: &AtomicBool,
    tx: &Sender<SpeedTestEvent>,
) -> Result<(f64, u64), SpeedOutcome> {
    emit(tx, SpeedPhase::Upload, None, 0)?;
    let phase_started = Instant::now();
    let mut total_bytes = 0u64;
    let mut last_rate = None;

    for &size in &UPLOAD_SIZES {
        check_cancel(cancel)?;
        let payload = vec![0u8; size as usize];
        check_cancel(cancel)?;
        let started = Instant::now();
        let response = match agent
            .post(&upload_url(size))
            .set("Content-Type", "application/octet-stream")
            .send_bytes(&payload)
        {
            Ok(response) => response,
            // Keep earlier completed upload sizes when a larger one is refused.
            Err(ureq::Error::Status(403, _)) if last_rate.is_some() => {
                check_cancel(cancel)?;
                break;
            }
            Err(error) => {
                check_cancel(cancel)?;
                return Err(map_ureq_error(error));
            }
        };
        let elapsed = started.elapsed();
        check_cancel(cancel)?;
        let mut scratch = [0u8; 256];
        let mut reader = response.into_reader();
        let _ = reader.read(&mut scratch);
        let Some(rate) = mbps(size, elapsed) else {
            return Err(SpeedOutcome::Failed(
                "The upload test finished too quickly to measure.".to_string(),
            ));
        };
        last_rate = Some(rate);
        total_bytes = total_bytes.saturating_add(size);
        emit(tx, SpeedPhase::Upload, Some(rate), total_bytes)?;
        if elapsed >= MIN_STAGE || phase_started.elapsed() >= MAX_PHASE {
            break;
        }
    }

    check_cancel(cancel)?;
    let Some(rate) = last_rate else {
        return Err(SpeedOutcome::Failed(
            "The upload test did not finish.".to_string(),
        ));
    };
    Ok((rate, total_bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_cloudflare_endpoint_urls() {
        assert_eq!(
            download_url(0),
            "https://speed.cloudflare.com/__down?bytes=0"
        );
        assert_eq!(
            download_url(8_000_000),
            "https://speed.cloudflare.com/__down?bytes=8000000"
        );
        assert_eq!(
            upload_url(1_000_000),
            "https://speed.cloudflare.com/__up?bytes=1000000"
        );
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

    #[test]
    fn formats_speeds_with_sensible_precision() {
        assert_eq!(format_speed(0.0), "0.00 Mbps");
        assert_eq!(format_speed(9.876), "9.88 Mbps");
        assert_eq!(format_speed(42.34), "42.3 Mbps");
        assert_eq!(format_speed(f64::NAN), "—");
        assert_eq!(format_speed(-1.0), "—");
    }

    #[test]
    fn labels_cloudflare_colo_safely() {
        assert_eq!(server_label(Some("pit")), "Cloudflare (PIT)");
        assert_eq!(server_label(Some(" PIT ")), "Cloudflare (PIT)");
        assert_eq!(server_label(None), "Cloudflare");
        assert_eq!(server_label(Some("")), "Cloudflare");
        assert_eq!(server_label(Some("bad code")), "Cloudflare");
        assert_eq!(server_label(Some("TOOLONGCODE")), "Cloudflare");
    }
}
