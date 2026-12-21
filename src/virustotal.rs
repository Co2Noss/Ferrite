//! VirusTotal API v3 lookup by SHA-256 hash.
//!
//! Only the SHA-256 hash is sent to VirusTotal. File contents never leave the
//! machine. Response interpretation is kept separate from networking so it can
//! be unit-tested without credentials or internet access.

use serde_json::Value;

pub const VT_API_BASE: &str = "https://www.virustotal.com/api/v3/files/";
pub const VT_FILE_REPORT_BASE: &str = "https://www.virustotal.com/gui/file/";
pub const VT_API_KEY_PAGE: &str = "https://www.virustotal.com/gui/my/apikey";

/// Outcome category of a VirusTotal hash lookup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VirusTotalStatus {
    /// Lookup succeeded and no engine flagged the file.
    Clean,
    /// At least one engine reported the file as malicious or suspicious.
    Flagged,
    /// VirusTotal has no report for this hash (HTTP 404).
    NotFound,
    /// API quota reached (HTTP 429).
    RateLimited,
    /// No API key is configured locally.
    MissingApiKey,
    /// VirusTotal rejected the API key (HTTP 401).
    InvalidApiKey,
    /// The key is not allowed to use this endpoint (HTTP 403).
    Forbidden,
    /// VirusTotal returned a server error (HTTP 5xx).
    ServerError,
    /// The request could not reach VirusTotal.
    NetworkError,
    /// The response was malformed or could not be interpreted.
    InvalidResponse,
}

impl VirusTotalStatus {
    pub fn label(self) -> &'static str {
        match self {
            VirusTotalStatus::Clean => "Clean",
            VirusTotalStatus::Flagged => "Flagged",
            VirusTotalStatus::NotFound => "Unknown / not found",
            VirusTotalStatus::RateLimited => "Rate limited",
            VirusTotalStatus::MissingApiKey => "API key required",
            VirusTotalStatus::InvalidApiKey => "Invalid API key",
            VirusTotalStatus::Forbidden => "Access denied",
            VirusTotalStatus::ServerError => "VirusTotal server error",
            VirusTotalStatus::NetworkError => "Network error",
            VirusTotalStatus::InvalidResponse => "Unexpected response",
        }
    }

    /// True for a final, useful lookup result.
    pub fn is_conclusive(self) -> bool {
        matches!(
            self,
            VirusTotalStatus::Clean | VirusTotalStatus::Flagged | VirusTotalStatus::NotFound
        )
    }
}

/// True when a run of lookups must stop after this status.
///
/// A rate limit, a key problem, or a network/server failure would repeat for
/// every remaining hash, so the run stops instead of retrying or pushing past
/// the quota.
pub fn stops_run(status: VirusTotalStatus) -> bool {
    matches!(
        status,
        VirusTotalStatus::RateLimited
            | VirusTotalStatus::MissingApiKey
            | VirusTotalStatus::InvalidApiKey
            | VirusTotalStatus::Forbidden
            | VirusTotalStatus::ServerError
            | VirusTotalStatus::NetworkError
    )
}

/// One engine that marked the file as malicious or suspicious.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum EngineVerdict {
    Suspicious,
    Malicious,
}

impl EngineVerdict {
    pub fn label(self) -> &'static str {
        match self {
            EngineVerdict::Malicious => "Malicious",
            EngineVerdict::Suspicious => "Suspicious",
        }
    }
}

/// A single flagging engine and the finding label VirusTotal returned for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EngineFinding {
    pub engine: String,
    pub verdict: EngineVerdict,
    pub result: String,
}

/// Parsed lookup result shown in the process details panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VirusTotalReport {
    pub sha256: String,
    pub status: VirusTotalStatus,
    pub malicious: u32,
    pub suspicious: u32,
    pub undetected: u32,
    pub harmless: u32,
    pub timeout: u32,
    pub confirmed_timeout: u32,
    pub failure: u32,
    pub type_unsupported: u32,
    pub flagged_engines: Vec<EngineFinding>,
    pub message: String,
    pub report_url: String,
}

impl VirusTotalReport {
    fn new(status: VirusTotalStatus, sha256: &str, message: impl Into<String>) -> Self {
        let normalized = sha256.to_ascii_lowercase();
        Self {
            report_url: report_url(&normalized),
            sha256: normalized,
            status,
            malicious: 0,
            suspicious: 0,
            undetected: 0,
            harmless: 0,
            timeout: 0,
            confirmed_timeout: 0,
            failure: 0,
            type_unsupported: 0,
            flagged_engines: Vec::new(),
            message: message.into(),
        }
    }

    /// Total engines that returned a verdict (malicious, suspicious, undetected, or harmless).
    pub fn engines_total(&self) -> u32 {
        self.malicious
            .saturating_add(self.suspicious)
            .saturating_add(self.undetected)
            .saturating_add(self.harmless)
    }

    /// Every engine report in the VirusTotal stats, including engines with no verdict.
    pub fn reported_total(&self) -> u32 {
        self.engines_total()
            .saturating_add(self.timeout)
            .saturating_add(self.confirmed_timeout)
            .saturating_add(self.failure)
            .saturating_add(self.type_unsupported)
    }

    /// Engines that flagged the file (malicious + suspicious).
    pub fn detections(&self) -> u32 {
        self.malicious.saturating_add(self.suspicious)
    }
}

/// Validate that a string is a 64-character hexadecimal SHA-256 digest.
pub fn is_sha256_hex(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Build the public VirusTotal GUI link for a SHA-256 hash.
pub fn report_url(sha256: &str) -> String {
    format!("{VT_FILE_REPORT_BASE}{}", sha256.to_ascii_lowercase())
}

fn json_u32(value: Option<&Value>) -> u32 {
    value
        .and_then(Value::as_u64)
        .map(|n| n.min(u32::MAX as u64) as u32)
        .unwrap_or(0)
}

/// Read the engines that flagged the file from `last_analysis_results`.
///
/// Engine names and finding labels are untrusted text. They are trimmed and
/// length-capped, and malformed entries are skipped without failing the report.
pub fn parse_engine_findings(root: &Value) -> Vec<EngineFinding> {
    let Some(results) = root
        .get("data")
        .and_then(|data| data.get("attributes"))
        .and_then(|attributes| attributes.get("last_analysis_results"))
        .and_then(Value::as_object)
    else {
        return Vec::new();
    };
    let mut findings = Vec::new();
    for (engine, entry) in results {
        let Some(entry) = entry.as_object() else {
            continue;
        };
        let verdict = match entry
            .get("category")
            .and_then(Value::as_str)
            .map(|value| value.trim().to_ascii_lowercase())
            .as_deref()
        {
            Some("malicious") => EngineVerdict::Malicious,
            Some("suspicious") => EngineVerdict::Suspicious,
            _ => continue,
        };
        let engine = engine.trim();
        if engine.is_empty() {
            continue;
        }
        let result = entry
            .get("result")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        findings.push(EngineFinding {
            engine: engine.chars().take(80).collect(),
            verdict,
            result: result.chars().take(160).collect(),
        });
    }
    findings.sort_by(|a, b| {
        b.verdict
            .cmp(&a.verdict)
            .then_with(|| a.engine.to_ascii_lowercase().cmp(&b.engine.to_ascii_lowercase()))
    });
    findings.truncate(64);
    findings
}

/// Turn a raw VirusTotal HTTP status and response body into a report.
///
/// This function never performs I/O, which makes every status mapping easy to
/// test. The exact error body is intentionally not shown to the user.
pub fn interpret_response(http_status: u16, body: &str, sha256: &str) -> VirusTotalReport {
    match http_status {
        200 => {
            let parsed: Result<Value, _> = serde_json::from_str(body);
            let Ok(root) = parsed else {
                return VirusTotalReport::new(
                    VirusTotalStatus::InvalidResponse,
                    sha256,
                    "VirusTotal returned a response that could not be read.",
                );
            };
            let stats = root
                .get("data")
                .and_then(|data| data.get("attributes"))
                .and_then(|attributes| attributes.get("last_analysis_stats"));
            let Some(stats) = stats else {
                return VirusTotalReport::new(
                    VirusTotalStatus::InvalidResponse,
                    sha256,
                    "VirusTotal returned no analysis statistics for this file.",
                );
            };

            let mut report = VirusTotalReport::new(
                VirusTotalStatus::Clean,
                sha256,
                "No engines flagged this file.",
            );
            report.malicious = json_u32(stats.get("malicious"));
            report.suspicious = json_u32(stats.get("suspicious"));
            report.undetected = json_u32(stats.get("undetected"));
            report.harmless = json_u32(stats.get("harmless"));
            report.timeout = json_u32(stats.get("timeout"));
            report.confirmed_timeout = json_u32(stats.get("confirmed-timeout"));
            report.failure = json_u32(stats.get("failure"));
            report.type_unsupported = json_u32(stats.get("type-unsupported"));
            report.flagged_engines = parse_engine_findings(&root);

            if report.engines_total() == 0 {
                report.status = VirusTotalStatus::InvalidResponse;
                report.message =
                    "VirusTotal has no engine verdicts for this file yet. Try again later."
                        .to_string();
                return report;
            }

            if report.malicious > 0 || report.suspicious > 0 {
                report.status = VirusTotalStatus::Flagged;
                report.message = format!(
                    "{} of {} engines flagged this file ({} malicious, {} suspicious).",
                    report.detections(),
                    report.engines_total(),
                    report.malicious,
                    report.suspicious
                );
            } else {
                report.status = VirusTotalStatus::Clean;
                report.message = format!(
                    "No engines flagged this file ({} undetected, {} harmless).",
                    report.undetected, report.harmless
                );
            }
            report
        }
        404 => VirusTotalReport::new(
            VirusTotalStatus::NotFound,
            sha256,
            "VirusTotal has no report for this hash yet. The file may be new, uncommon, or not yet analyzed.",
        ),
        429 => VirusTotalReport::new(
            VirusTotalStatus::RateLimited,
            sha256,
            "VirusTotal rate limit reached. Wait about a minute, then try again. Free API keys allow only a few lookups per minute.",
        ),
        401 => VirusTotalReport::new(
            VirusTotalStatus::InvalidApiKey,
            sha256,
            "VirusTotal rejected the API key. Check the key or replace the saved key.",
        ),
        403 => VirusTotalReport::new(
            VirusTotalStatus::Forbidden,
            sha256,
            "VirusTotal refused this request. The API key may not have access to hash lookups.",
        ),
        code if (500..=599).contains(&code) => VirusTotalReport::new(
            VirusTotalStatus::ServerError,
            sha256,
            format!("VirusTotal is having trouble right now (HTTP {code}). Try again later."),
        ),
        code => VirusTotalReport::new(
            VirusTotalStatus::InvalidResponse,
            sha256,
            format!("Unexpected response from VirusTotal (HTTP {code})."),
        ),
    }
}

/// Look up a process SHA-256 hash using a user-supplied VirusTotal API key.
///
/// The key is sent only in the `x-apikey` header and is never logged.
#[cfg(windows)]
pub fn lookup_hash(api_key: &str, sha256: &str) -> VirusTotalReport {
    use std::time::Duration;

    let key = api_key.trim();
    let hash = sha256.trim().to_ascii_lowercase();
    if key.is_empty() {
        return VirusTotalReport::new(
            VirusTotalStatus::MissingApiKey,
            &hash,
            "Enter a VirusTotal API key before checking a hash.",
        );
    }
    if !is_sha256_hex(&hash) {
        return VirusTotalReport::new(
            VirusTotalStatus::InvalidResponse,
            &hash,
            "The selected file does not have a valid SHA-256 hash.",
        );
    }

    // ureq only uses native-tls when the agent gets an explicit connector.
    let tls = match ureq::native_tls::TlsConnector::new() {
        Ok(connector) => std::sync::Arc::new(connector),
        Err(error) => {
            return VirusTotalReport::new(
                VirusTotalStatus::NetworkError,
                &hash,
                format!("Could not start HTTPS for VirusTotal: {error}. Check your internet connection and try again."),
            );
        }
    };

    let url = format!("{VT_API_BASE}{hash}");
    let agent = ureq::AgentBuilder::new()
        .tls_connector(tls)
        .timeout(Duration::from_secs(30))
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(20))
        .timeout_write(Duration::from_secs(10))
        .build();

    match agent
        .get(&url)
        .set("x-apikey", key)
        .set("accept", "application/json")
        .call()
    {
        Ok(response) => {
            let status = response.status();
            let body = response.into_string().unwrap_or_default();
            interpret_response(status, &body, &hash)
        }
        Err(ureq::Error::Status(status, response)) => {
            let body = response.into_string().unwrap_or_default();
            interpret_response(status, &body, &hash)
        }
        Err(ureq::Error::Transport(error)) => VirusTotalReport::new(
            VirusTotalStatus::NetworkError,
            &hash,
            format!("Could not reach VirusTotal: {error}. Check your internet connection and try again."),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HASH: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    #[test]
    fn validates_sha256_hex_strings() {
        assert!(is_sha256_hex(HASH));
        assert!(is_sha256_hex(&HASH.to_uppercase()));
        assert!(!is_sha256_hex("abc"));
        assert!(!is_sha256_hex(&"g".repeat(64)));
        assert!(!is_sha256_hex(&format!("{HASH}0")));
    }

    #[test]
    fn builds_lowercase_report_url() {
        assert_eq!(
            report_url(&HASH.to_uppercase()),
            format!("https://www.virustotal.com/gui/file/{HASH}")
        );
    }

    #[test]
    fn clean_response() {
        let body = r#"{
            "data": {
                "attributes": {
                    "last_analysis_stats": {
                        "malicious": 0, "suspicious": 0, "undetected": 58,
                        "harmless": 4, "timeout": 0, "failure": 1,
                        "type-unsupported": 7
                    }
                }
            }
        }"#;
        let report = interpret_response(200, body, HASH);
        assert_eq!(report.status, VirusTotalStatus::Clean);
        assert_eq!(report.malicious, 0);
        assert_eq!(report.suspicious, 0);
        assert_eq!(report.undetected, 58);
        assert_eq!(report.harmless, 4);
        assert_eq!(report.engines_total(), 62);
        assert!(report.status.is_conclusive());
        assert!(report.message.contains("No engines flagged"));
        assert_eq!(report.report_url, format!("https://www.virustotal.com/gui/file/{HASH}"));
    }

    #[test]
    fn flagged_response_counts_malicious_and_suspicious() {
        let body = r#"{"data":{"attributes":{"last_analysis_stats":{
            "malicious": 7, "suspicious": 2, "undetected": 50, "harmless": 3
        }}}}"#;
        let report = interpret_response(200, body, HASH);
        assert_eq!(report.status, VirusTotalStatus::Flagged);
        assert_eq!(report.detections(), 9);
        assert_eq!(report.engines_total(), 62);
        assert!(report.message.contains("9 of 62"));
    }

    #[test]
    fn suspicious_only_is_flagged() {
        let body = r#"{"data":{"attributes":{"last_analysis_stats":{
            "malicious": 0, "suspicious": 1, "undetected": 60, "harmless": 1
        }}}}"#;
        let report = interpret_response(200, body, HASH);
        assert_eq!(report.status, VirusTotalStatus::Flagged);
        assert_eq!(report.detections(), 1);
    }

    #[test]
    fn not_found_response_is_unknown_not_error() {
        let body = r#"{"error":{"code":"NotFoundError","message":"File not found"}}"#;
        let report = interpret_response(404, body, HASH);
        assert_eq!(report.status, VirusTotalStatus::NotFound);
        assert_eq!(report.status.label(), "Unknown / not found");
        assert!(report.status.is_conclusive());
        assert!(report.message.contains("no report"));
        assert_eq!(report.engines_total(), 0);
    }

    #[test]
    fn rate_limited_response() {
        let report = interpret_response(429, r#"{"error":{"code":"QuotaExceededError"}}"#, HASH);
        assert_eq!(report.status, VirusTotalStatus::RateLimited);
        assert_eq!(report.status.label(), "Rate limited");
        assert!(!report.status.is_conclusive());
        assert!(report.message.contains("rate limit"));
    }

    #[test]
    fn auth_and_permission_errors() {
        assert_eq!(
            interpret_response(401, "", HASH).status,
            VirusTotalStatus::InvalidApiKey
        );
        assert_eq!(
            interpret_response(403, "", HASH).status,
            VirusTotalStatus::Forbidden
        );
    }

    #[test]
    fn server_and_unexpected_statuses() {
        let server = interpret_response(503, "<html>unavailable</html>", HASH);
        assert_eq!(server.status, VirusTotalStatus::ServerError);
        assert!(server.message.contains("HTTP 503"));

        let weird = interpret_response(418, "", HASH);
        assert_eq!(weird.status, VirusTotalStatus::InvalidResponse);
        assert!(weird.message.contains("HTTP 418"));
    }

    #[test]
    fn malformed_or_incomplete_success_body_is_invalid_response() {
        assert_eq!(
            interpret_response(200, "not json", HASH).status,
            VirusTotalStatus::InvalidResponse
        );
        assert_eq!(
            interpret_response(200, r#"{"data":{}}"#, HASH).status,
            VirusTotalStatus::InvalidResponse
        );
        let no_verdicts = r#"{"data":{"attributes":{"last_analysis_stats":{
            "malicious": 0, "suspicious": 0, "undetected": 0, "harmless": 0
        }}}}"#;
        assert_eq!(
            interpret_response(200, no_verdicts, HASH).status,
            VirusTotalStatus::InvalidResponse
        );
    }

    #[test]
    fn run_stops_on_quota_key_and_network_failures() {
        for status in [
            VirusTotalStatus::RateLimited,
            VirusTotalStatus::MissingApiKey,
            VirusTotalStatus::InvalidApiKey,
            VirusTotalStatus::Forbidden,
            VirusTotalStatus::ServerError,
            VirusTotalStatus::NetworkError,
        ] {
            assert!(stops_run(status), "{status:?} should stop a run");
        }
        for status in [
            VirusTotalStatus::Clean,
            VirusTotalStatus::Flagged,
            VirusTotalStatus::NotFound,
            VirusTotalStatus::InvalidResponse,
        ] {
            assert!(!stops_run(status), "{status:?} should not stop a run");
        }
    }

    #[test]
    fn parses_flagged_engines_and_finding_labels() {
        let body = r#"{
            "data": {
                "attributes": {
                    "last_analysis_stats": {
                        "malicious": 1, "suspicious": 1, "undetected": 68,
                        "harmless": 0, "timeout": 0, "confirmed-timeout": 0,
                        "failure": 0, "type-unsupported": 4
                    },
                    "last_analysis_results": {
                        "Trapmine": {"category": "malicious", "result": "Malicious.moderate.ml.score"},
                        "Alpha": {"category": "suspicious", "result": "Suspicious heuristic"},
                        "CleanEngine": {"category": "undetected", "result": null},
                        "Broken": "not an object",
                        "": {"category": "malicious", "result": "ignored"},
                        "LongLabel": {"category": "malicious", "result": ""}
                    }
                }
            }
        }"#;
        let report = interpret_response(200, body, HASH);
        assert_eq!(report.status, VirusTotalStatus::Flagged);
        assert_eq!(report.reported_total(), 74);
        assert_eq!(report.engines_total(), 70);
        assert_eq!(report.type_unsupported, 4);
        assert_eq!(report.flagged_engines.len(), 3);
        assert_eq!(report.flagged_engines[0].engine, "LongLabel");
        assert_eq!(report.flagged_engines[0].verdict, EngineVerdict::Malicious);
        assert_eq!(report.flagged_engines[0].result, "");
        assert_eq!(report.flagged_engines[1].engine, "Trapmine");
        assert_eq!(report.flagged_engines[1].result, "Malicious.moderate.ml.score");
        assert_eq!(report.flagged_engines[2].engine, "Alpha");
        assert_eq!(report.flagged_engines[2].verdict, EngineVerdict::Suspicious);
        assert_eq!(report.flagged_engines[2].verdict.label(), "Suspicious");
    }

    #[test]
    fn missing_engine_results_still_give_a_valid_report() {
        let body = r#"{"data":{"attributes":{"last_analysis_results": [],
            "last_analysis_stats":{"malicious": 1, "suspicious": 0, "undetected": 2}
        }}}"#;
        let report = interpret_response(200, body, HASH);
        assert_eq!(report.status, VirusTotalStatus::Flagged);
        assert_eq!(report.detections(), 1);
        assert!(report.flagged_engines.is_empty());
    }

    #[test]
    fn upper_case_hash_is_normalized_in_report() {
        let body = r#"{"data":{"attributes":{"last_analysis_stats":{
            "malicious": 0, "suspicious": 0, "undetected": 1, "harmless": 0
        }}}}"#;
        let report = interpret_response(200, body, &HASH.to_uppercase());
        assert_eq!(report.sha256, HASH);
        assert_eq!(report.report_url, format!("https://www.virustotal.com/gui/file/{HASH}"));
    }
}
