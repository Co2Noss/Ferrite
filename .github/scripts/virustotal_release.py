#!/usr/bin/env python3
"""Upload a released ferrite.exe to VirusTotal and record the result in README.md.

Only the main-branch release workflow runs this script. It uploads the published
release executable, waits for the analysis, and replaces the text between the
VirusTotal markers in README.md. The API key comes from the VT_API_KEY
environment variable and is never printed.
"""

from __future__ import annotations

import argparse
import datetime as dt
import hashlib
import json
import os
import re
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
import uuid
from pathlib import Path

API_BASE = "https://www.virustotal.com/api/v3"
REPORT_BASE = "https://www.virustotal.com/gui/file/"
START_MARKER = "<!-- virustotal:start -->"
END_MARKER = "<!-- virustotal:end -->"
POLL_INTERVAL_SECONDS = 30
ANALYSIS_TIMEOUT_SECONDS = 15 * 60
MAX_DIRECT_UPLOAD_BYTES = 32 * 1024 * 1024
TAG_PATTERN = re.compile(r"v[0-9A-Za-z][0-9A-Za-z._+-]*")
SHA256_PATTERN = re.compile(r"[0-9a-f]{64}")
STAT_LABELS = {
    "undetected": "undetected",
    "harmless": "harmless",
    "timeout": "timeout",
    "confirmed-timeout": "confirmed timeout",
    "failure": "failed",
    "type-unsupported": "type-unsupported",
}
CHART_LABELS = {
    "malicious": "Malicious",
    "suspicious": "Suspicious",
    "undetected": "Undetected",
    "harmless": "Harmless",
    "timeout": "Timeout",
    "confirmed-timeout": "Confirmed timeout",
    "failure": "Failed",
    "type-unsupported": "Type unsupported",
}
MAX_ENGINE_ROWS = 15
MAX_FLAGGED_ENGINES = 64


class VirusTotalError(Exception):
    """A release scan failure with a message safe to show in workflow logs."""


class _NoRedirect(urllib.request.HTTPRedirectHandler):
    # The API key header must never be forwarded to another host.
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        raise urllib.error.HTTPError(
            req.full_url, code, "Unexpected redirect from VirusTotal", headers, fp
        )


_OPENER = urllib.request.build_opener(_NoRedirect())


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def split_readme(text: str) -> tuple[int, int]:
    if text.count(START_MARKER) != 1 or text.count(END_MARKER) != 1:
        raise VirusTotalError(
            "README.md must contain exactly one virustotal:start marker and one virustotal:end marker."
        )
    start = text.index(START_MARKER)
    end = text.index(END_MARKER)
    if end < start:
        raise VirusTotalError(
            "The virustotal:end marker must come after virustotal:start in README.md."
        )
    return start, end


def readme_section(text: str) -> str:
    start, end = split_readme(text)
    return text[start + len(START_MARKER) : end]


def hash_recorded(text: str, sha256: str) -> bool:
    return sha256.lower() in readme_section(text).lower()


def stat_value(stats: dict, key: str) -> int:
    value = stats.get(key, 0) if isinstance(stats, dict) else 0
    if isinstance(value, bool) or not isinstance(value, int) or value < 0:
        return 0
    return value


def scan_date(timestamp: object) -> str:
    if isinstance(timestamp, (int, float)) and timestamp > 0:
        date = dt.datetime.fromtimestamp(timestamp, tz=dt.timezone.utc)
    else:
        date = dt.datetime.now(tz=dt.timezone.utc)
    return date.strftime("%Y-%m-%d")


def scan_total(stats: dict) -> int:
    if not isinstance(stats, dict):
        return 0
    return sum(stat_value(stats, key) for key in stats if isinstance(key, str))


def breakdown_items(stats: dict) -> list[tuple[str, int]]:
    if not isinstance(stats, dict):
        return []
    keys = [key for key in STAT_LABELS if stat_value(stats, key) > 0]
    keys.extend(
        sorted(
            key
            for key in stats
            if isinstance(key, str)
            and key not in STAT_LABELS
            and key not in ("malicious", "suspicious")
            and stat_value(stats, key) > 0
        )
    )
    return [(key, stat_value(stats, key)) for key in keys]


def summarize_scan(stats: dict, scanned: str) -> str:
    total = scan_total(stats)
    if total == 0:
        return f"VirusTotal returned no engine verdicts for `ferrite.exe` (scanned {scanned})."
    malicious = stat_value(stats, "malicious")
    suspicious = stat_value(stats, "suspicious")
    breakdown = ", ".join(
        f"{count} {STAT_LABELS.get(key, key.replace('_', ' ').replace('-', ' '))}"
        for key, count in breakdown_items(stats)
    )
    details = f"{breakdown}; scanned {scanned}" if breakdown else f"scanned {scanned}"
    return (
        f"VirusTotal reports **{malicious} malicious and {suspicious} suspicious "
        f"detections out of {total} engines** for `ferrite.exe` ({details})."
    )


def chart_items(stats: dict) -> list[tuple[str, int]]:
    if not isinstance(stats, dict):
        return []
    items: list[tuple[str, int]] = []
    for key in stats:
        if not isinstance(key, str):
            continue
        count = stat_value(stats, key)
        if count <= 0:
            continue
        label = CHART_LABELS.get(key, key.replace("_", " ").replace("-", " ").strip().capitalize())
        label = " ".join(label.replace('"', "'").split())[:40] or "Other"
        items.append((label, count))
    # Largest slices first so the main result is easy to find.
    items.sort(key=lambda item: (-item[1], item[0].casefold()))
    return items


def format_chart(stats: dict) -> str:
    items = chart_items(stats)
    if not items:
        return ""
    lines = ["```mermaid", "pie showData", "    title VirusTotal engine results"]
    for label, count in items:
        lines.append(f'    "{label}" : {count}')
    lines.append("```")
    return "\n".join(lines)


def markdown_cell(value: object, limit: int) -> str:
    text = " ".join(str(value or "").split())
    text = text.replace("\\", "\\\\").replace("|", "\\|").replace("`", "'")
    return text[:limit]


def format_engine_section(
    engine_results: list[dict[str, str]] | None, stats: dict | None = None
) -> str:
    if engine_results is None:
        return (
            "VirusTotal did not return the engine breakdown for this scan. "
            "Open the report for the per-engine list."
        )
    if not engine_results:
        flagged = 0
        if isinstance(stats, dict):
            flagged = sum(stat_value(stats, key) for key in ("malicious", "suspicious"))
        if flagged > 0:
            return (
                f"VirusTotal counted {flagged} flagged engine report"
                f"{'s' if flagged != 1 else ''} for this file, but it did not return "
                "their names. Open the report for the per-engine list."
            )
        return "No engine flagged this file."

    lines = ["| Engine | Verdict | Finding label |", "| --- | --- | --- |"]
    for item in engine_results[:MAX_ENGINE_ROWS]:
        category = str(item.get("category", "")).strip().lower()
        verdict = "Malicious" if category == "malicious" else "Suspicious"
        engine = markdown_cell(item.get("engine"), 60) or "Unknown engine"
        result = markdown_cell(item.get("result"), 140)
        label = f"`{result}`" if result else "No label reported"
        lines.append(f"| {engine} | {verdict} | {label} |")
    table = "\n".join(lines)
    remaining = len(engine_results) - MAX_ENGINE_ROWS
    if remaining > 0:
        engine_word = "engine" if remaining == 1 else "engines"
        if len(engine_results) >= MAX_FLAGGED_ENGINES:
            more = f"At least {remaining} more {engine_word} flagged this file."
        else:
            more = f"{remaining} more {engine_word} flagged this file."
        table += f"\n\n{more} Open the full report for every engine."
    table += (
        "\n\nFinding labels are copied from VirusTotal. A label is that engine's own "
        "finding name, not a confirmed malware family."
    )
    return table


def parse_engine_results(payload: object) -> list[dict[str, str]] | None:
    if not isinstance(payload, dict):
        return None
    data = payload.get("data")
    attributes = data.get("attributes") if isinstance(data, dict) else None
    results = attributes.get("last_analysis_results") if isinstance(attributes, dict) else None
    if not isinstance(results, dict):
        return None

    findings: list[dict[str, str]] = []
    for engine, entry in results.items():
        if not isinstance(entry, dict):
            continue
        category = str(entry.get("category") or "").strip().lower()
        if category not in ("malicious", "suspicious"):
            continue
        engine_name = " ".join(str(engine).split())[:80]
        if not engine_name:
            continue
        raw_result = entry.get("result")
        result = " ".join(raw_result.split())[:160] if isinstance(raw_result, str) else ""
        findings.append({"engine": engine_name, "category": category, "result": result})
    findings.sort(
        key=lambda item: (
            0 if item["category"] == "malicious" else 1,
            item["engine"].casefold(),
        )
    )
    return findings[:MAX_FLAGGED_ENGINES]


def fetch_engine_results(sha256: str, api_key: str) -> list[dict[str, str]] | None:
    try:
        payload = api_json(f"{API_BASE}/files/{sha256}", api_key)
    except VirusTotalError as error:
        print(f"Warning: could not read the VirusTotal engine breakdown: {error}")
        return None
    return parse_engine_results(payload)


def format_result(
    tag: str,
    sha256: str,
    stats: dict,
    timestamp: object = None,
    engine_results: list[dict[str, str]] | None = None,
) -> str:
    if not TAG_PATTERN.fullmatch(tag):
        raise VirusTotalError(f"Invalid release tag: {tag!r}.")
    if not SHA256_PATTERN.fullmatch(sha256):
        raise VirusTotalError("Refusing to write an invalid SHA-256 digest to README.md.")
    summary = summarize_scan(stats, scan_date(timestamp))
    parts = [
        f"Latest release **{tag}**: {summary} "
        f"[View the VirusTotal report]({REPORT_BASE}{sha256})."
    ]
    chart = format_chart(stats)
    if chart:
        parts.append(chart)
    parts.append(format_engine_section(engine_results, stats))
    return "\n\n".join(parts)


def retag_section(section: str, tag: str) -> str:
    pattern = re.compile(r"(Latest release \*\*)" + TAG_PATTERN.pattern + r"(\*\*:)")
    updated, count = pattern.subn(
        lambda match: f"{match.group(1)}{tag}{match.group(2)}", section, count=1
    )
    if count != 1:
        raise VirusTotalError(
            "README.md records this SHA-256 but has no valid latest-release line to update."
        )
    return updated


def update_readme_text(
    text: str,
    tag: str,
    sha256: str,
    stats: dict,
    timestamp: object = None,
    engine_results: list[dict[str, str]] | None = None,
) -> str:
    if not TAG_PATTERN.fullmatch(tag):
        raise VirusTotalError(f"Invalid release tag: {tag!r}.")
    start, end = split_readme(text)
    section = text[start + len(START_MARKER) : end]
    if hash_recorded(text, sha256):
        updated_section = retag_section(section, tag)
    else:
        updated_section = (
            "\n"
            + format_result(tag, sha256, stats, timestamp, engine_results)
            + "\n"
        )
    if updated_section == section:
        return text
    return text[: start + len(START_MARKER)] + updated_section + text[end:]


def retry_delay(value: str | None) -> int:
    if value:
        try:
            return max(5, min(int(value.strip()), 120))
        except ValueError:
            pass
    return 60


def error_message(body: str) -> str:
    try:
        parsed = json.loads(body)
        error = parsed.get("error") if isinstance(parsed, dict) else None
        if isinstance(error, dict):
            parts = [
                str(error[key])
                for key in ("code", "message")
                if error.get(key)
            ]
            if parts:
                return ": ".join(parts)
    except (TypeError, ValueError):
        pass
    compact = " ".join(body.split())
    return compact[:300] if compact else "request failed"


def api_json(
    url: str,
    api_key: str,
    *,
    data: bytes | None = None,
    content_type: str | None = None,
    timeout: int = 60,
    retries: int = 2,
) -> dict:
    headers = {
        "x-apikey": api_key,
        "Accept": "application/json",
        "User-Agent": "Ferrite-release-workflow",
    }
    if content_type:
        headers["Content-Type"] = content_type
    method = "POST" if data is not None else "GET"

    for attempt in range(retries + 1):
        request = urllib.request.Request(url, data=data, headers=headers, method=method)
        try:
            with _OPENER.open(request, timeout=timeout) as response:
                raw = response.read()
            try:
                return json.loads(raw.decode("utf-8"))
            except (UnicodeDecodeError, ValueError) as error:
                raise VirusTotalError(f"VirusTotal returned invalid JSON: {error}.") from error
        except urllib.error.HTTPError as error:
            response_headers = error.headers
            try:
                body = error.read(8192).decode("utf-8", "replace")
            finally:
                error.close()
            if error.code == 429 and attempt < retries:
                delay = retry_delay(
                    response_headers.get("Retry-After") if response_headers else None
                )
                print(f"VirusTotal rate limit reached. Waiting {delay} seconds before retrying.")
                time.sleep(delay)
                continue
            message = (
                "Unexpected redirect from VirusTotal"
                if 300 <= error.code < 400
                else error_message(body)
            )
            raise VirusTotalError(
                f"VirusTotal request failed with HTTP {error.code}: {message}."
            ) from error
        except urllib.error.URLError as error:
            if attempt < retries:
                print(
                    f"VirusTotal request could not connect ({error.reason}). Retrying in 10 seconds."
                )
                time.sleep(10)
                continue
            raise VirusTotalError(f"Could not reach VirusTotal: {error.reason}.") from error
        except TimeoutError as error:
            if attempt < retries:
                print("VirusTotal request timed out. Retrying in 10 seconds.")
                time.sleep(10)
                continue
            raise VirusTotalError("VirusTotal request timed out.") from error

    raise VirusTotalError("VirusTotal request failed.")


def submit_file(asset_path: Path, api_key: str) -> str:
    data = asset_path.read_bytes()
    boundary = "----FerriteRelease" + uuid.uuid4().hex
    head = (
        f"--{boundary}\r\n"
        'Content-Disposition: form-data; name="file"; filename="ferrite.exe"\r\n'
        "Content-Type: application/octet-stream\r\n\r\n"
    ).encode("utf-8")
    tail = f"\r\n--{boundary}--\r\n".encode("ascii")
    payload = api_json(
        f"{API_BASE}/files",
        api_key,
        data=head + data + tail,
        content_type=f"multipart/form-data; boundary={boundary}",
        timeout=180,
    )
    node = payload.get("data") if isinstance(payload, dict) else None
    analysis_id = node.get("id") if isinstance(node, dict) else None
    if not isinstance(analysis_id, str) or not analysis_id.strip():
        raise VirusTotalError("VirusTotal upload response did not include an analysis ID.")
    return analysis_id


def wait_for_analysis(analysis_id: str, api_key: str) -> tuple[dict, object]:
    quoted = urllib.parse.quote(analysis_id, safe="")
    deadline = time.monotonic() + ANALYSIS_TIMEOUT_SECONDS
    last_status = "unknown"

    while True:
        payload = api_json(f"{API_BASE}/analyses/{quoted}", api_key)
        node = payload.get("data") if isinstance(payload, dict) else None
        attributes = node.get("attributes") if isinstance(node, dict) else None
        if not isinstance(attributes, dict):
            raise VirusTotalError("VirusTotal analysis response was missing attributes.")
        status = attributes.get("status")
        if status == "completed":
            stats = attributes.get("stats")
            if not isinstance(stats, dict):
                raise VirusTotalError("VirusTotal completed analysis had no stats.")
            return stats, attributes.get("date")
        if status not in ("queued", "in-progress"):
            raise VirusTotalError(
                f"VirusTotal returned an unexpected analysis status: {status!r}."
            )
        last_status = status
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            raise VirusTotalError(
                "VirusTotal analysis did not finish within "
                f"{ANALYSIS_TIMEOUT_SECONDS // 60} minutes (last status: {last_status})."
            )
        time.sleep(min(POLL_INTERVAL_SECONDS, remaining))


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Upload a released ferrite.exe to VirusTotal and update README.md."
    )
    parser.add_argument("--asset", type=Path, default=Path("release/ferrite.exe"))
    parser.add_argument("--tag", required=True)
    parser.add_argument("--readme", type=Path, default=Path("README.md"))
    args = parser.parse_args(argv)

    try:
        if not TAG_PATTERN.fullmatch(args.tag):
            raise VirusTotalError(f"Invalid release tag: {args.tag!r}.")
        if not args.asset.is_file():
            raise VirusTotalError(f"Release executable not found: {args.asset}.")
        size = args.asset.stat().st_size
        if size <= 0:
            raise VirusTotalError(f"Release executable is empty: {args.asset}.")
        if size > MAX_DIRECT_UPLOAD_BYTES:
            raise VirusTotalError(
                "Release executable is larger than 32 MB; direct VirusTotal upload is not supported by this workflow."
            )

        sha256 = sha256_file(args.asset)
        readme_text = args.readme.read_text(encoding="utf-8")
        if hash_recorded(readme_text, sha256):
            updated = update_readme_text(readme_text, args.tag, sha256, {}, 0)
            if updated != readme_text:
                args.readme.write_text(updated, encoding="utf-8", newline="\n")
                print(
                    f"README.md already records the VirusTotal result for SHA-256 {sha256}; "
                    f"updated the release tag to {args.tag} without re-uploading."
                )
            else:
                print(
                    f"README.md already records the VirusTotal result for SHA-256 {sha256}; skipping upload."
                )
            return 0

        api_key = os.environ.get("VT_API_KEY", "").strip()
        if not api_key:
            raise VirusTotalError(
                "VT_API_KEY is not set. Add a repository secret named VT_API_KEY with a VirusTotal API key, then re-run this workflow."
            )

        print(f"Uploading {args.asset} ({size} bytes, SHA-256 {sha256}) to VirusTotal...")
        analysis_id = submit_file(args.asset, api_key)
        print(
            f"VirusTotal analysis queued. Polling every {POLL_INTERVAL_SECONDS} seconds..."
        )
        stats, timestamp = wait_for_analysis(analysis_id, api_key)
        engine_results = fetch_engine_results(sha256, api_key)
        updated = update_readme_text(
            readme_text, args.tag, sha256, stats, timestamp, engine_results
        )
        if updated == readme_text:
            print("README.md already records this VirusTotal result; no update written.")
            return 0
        args.readme.write_text(updated, encoding="utf-8", newline="\n")
        print(f"Updated {args.readme} with the VirusTotal result for {args.tag}.")
        return 0
    except VirusTotalError as error:
        print(f"error: {error}", file=sys.stderr)
        return 1
    except OSError as error:
        print(f"error: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
