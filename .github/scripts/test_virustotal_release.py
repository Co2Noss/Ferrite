#!/usr/bin/env python3
"""Offline tests for the VirusTotal release script."""

from __future__ import annotations

import contextlib
import hashlib
import http.server
import importlib.util
import io
import json
import os
import pathlib
import sys
import tempfile
import threading
import unittest
from unittest import mock

SCRIPT = pathlib.Path(__file__).with_name("virustotal_release.py")
SPEC = importlib.util.spec_from_file_location("virustotal_release", SCRIPT)
vt = importlib.util.module_from_spec(SPEC)
assert SPEC.loader is not None
SPEC.loader.exec_module(vt)

SAMPLE_README = """# Ferrite

Intro.

<!-- virustotal:start -->
No VirusTotal result has been recorded yet.
<!-- virustotal:end -->

Other text.
"""
SHA = "a" * 64
SCAN_TIME = 1_700_000_000  # 2023-11-14 UTC
CLEAN_STATS = {
    "malicious": 0,
    "suspicious": 0,
    "undetected": 60,
    "harmless": 12,
    "timeout": 1,
    "confirmed-timeout": 3,
    "failure": 0,
    "type-unsupported": 2,
}


class _MockServer:
    def __init__(self, handler: type[http.server.BaseHTTPRequestHandler]) -> None:
        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
        self.base = f"http://127.0.0.1:{self.server.server_address[1]}"
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)

    def __enter__(self) -> _MockServer:
        self.thread.start()
        return self

    def __exit__(self, *exc: object) -> None:
        self.server.shutdown()
        self.server.server_close()
        self.thread.join(timeout=5)


class ReadmeUpdateTests(unittest.TestCase):
    def test_update_replaces_only_the_marked_section(self) -> None:
        updated = vt.update_readme_text(
            SAMPLE_README, "v1.2.3", SHA, CLEAN_STATS, SCAN_TIME
        )
        self.assertIn("Latest release **v1.2.3**", updated)
        self.assertIn(
            "**0 malicious and 0 suspicious detections out of 78 engines**", updated
        )
        self.assertIn(
            "60 undetected, 12 harmless, 1 timeout, 3 confirmed timeout, "
            "2 type-unsupported; scanned 2023-11-14",
            updated,
        )
        self.assertIn(f"{vt.REPORT_BASE}{SHA}", updated)
        self.assertIn("<!-- virustotal:start -->", updated)
        self.assertIn("<!-- virustotal:end -->", updated)
        self.assertNotIn("No VirusTotal result has been recorded yet.", updated)
        self.assertIn("Other text.", updated)

    def test_flagged_counts_are_reported_honestly(self) -> None:
        result = vt.format_result(
            "v2.0.0",
            SHA,
            {"malicious": 2, "suspicious": 1, "undetected": 50, "harmless": 10},
            SCAN_TIME,
        )
        self.assertIn(
            "**2 malicious and 1 suspicious detections out of 63 engines**", result
        )

    def test_flagged_result_includes_chart_and_engine_table(self) -> None:
        stats = {
            "malicious": 1,
            "suspicious": 0,
            "undetected": 68,
            "harmless": 0,
            "type-unsupported": 4,
        }
        engines = [
            {
                "engine": "Trapmine",
                "category": "malicious",
                "result": "Malicious.moderate.ml.score",
            }
        ]
        result = vt.format_result("v0.3.0", SHA, stats, SCAN_TIME, engines)
        self.assertIn("```mermaid\npie showData\n    title VirusTotal engine results", result)
        self.assertIn('    "Undetected" : 68', result)
        self.assertIn('    "Type unsupported" : 4', result)
        self.assertIn('    "Malicious" : 1', result)
        self.assertIn("| Trapmine | Malicious | `Malicious.moderate.ml.score` |", result)
        self.assertIn("not a confirmed malware family", result)

    def test_clean_scan_says_no_engine_flagged_it(self) -> None:
        result = vt.format_result("v1.2.3", SHA, CLEAN_STATS, SCAN_TIME, [])
        self.assertIn("No engine flagged this file.", result)
        self.assertIn('    "Undetected" : 60', result)

    def test_missing_engine_results_are_noted_honestly(self) -> None:
        result = vt.format_result("v1.2.3", SHA, CLEAN_STATS, SCAN_TIME, None)
        self.assertIn("did not return the engine breakdown", result)
        self.assertNotIn("No engine flagged this file.", result)

    def test_engine_table_escapes_text_and_caps_rows(self) -> None:
        engines = [
            {
                "engine": f"Engine|{index}`",
                "category": "malicious" if index == 0 else "suspicious",
                "result": "Bad|Label\nnext line",
            }
            for index in range(vt.MAX_ENGINE_ROWS + 2)
        ]
        result = vt.format_result("v1.2.3", SHA, CLEAN_STATS, SCAN_TIME, engines)
        self.assertIn("Engine\\|0'", result)
        self.assertIn("`Bad\\|Label next line`", result)
        self.assertIn("2 more engines flagged this file", result)
        self.assertNotIn("Engine|0`", result)

    def test_counted_flagged_engines_without_names_are_not_called_clean(self) -> None:
        stats = {"malicious": 2, "suspicious": 1, "undetected": 60}
        result = vt.format_result("v1.2.3", SHA, stats, SCAN_TIME, [])
        self.assertIn("counted 3 flagged engine reports", result)
        self.assertNotIn("No engine flagged this file.", result)

    def test_capped_engine_list_reports_at_least_the_remaining_count(self) -> None:
        engines = [
            {"engine": f"Engine {index}", "category": "malicious", "result": "Trojan"}
            for index in range(vt.MAX_FLAGGED_ENGINES)
        ]
        result = vt.format_result("v1.2.3", SHA, CLEAN_STATS, SCAN_TIME, engines)
        expected = vt.MAX_FLAGGED_ENGINES - vt.MAX_ENGINE_ROWS
        self.assertIn(f"At least {expected} more engines flagged this file", result)

    def test_parse_engine_results_skips_clean_and_sorts_malicious_first(self) -> None:
        payload = {
            "data": {
                "attributes": {
                    "last_analysis_results": {
                        "Zeta": {"category": "suspicious", "result": "Heuristic"},
                        "Alpha": {"category": "malicious", "result": "Trojan"},
                        "Clean": {"category": "undetected", "result": None},
                        "Broken": "not an object",
                    }
                }
            }
        }
        findings = vt.parse_engine_results(payload)
        self.assertEqual([item["engine"] for item in findings], ["Alpha", "Zeta"])
        self.assertIsNone(vt.parse_engine_results({"data": {}}))

    def test_zero_engine_verdicts_use_honest_wording(self) -> None:
        result = vt.format_result("v1.0.0", SHA, {}, SCAN_TIME)
        self.assertIn("returned no engine verdicts", result)

    def test_same_hash_same_tag_skips_update(self) -> None:
        updated = vt.update_readme_text(
            SAMPLE_README, "v1.2.3", SHA, CLEAN_STATS, SCAN_TIME
        )
        self.assertTrue(vt.hash_recorded(updated, SHA))
        same = vt.update_readme_text(updated, "v1.2.3", SHA, {"malicious": 99}, SCAN_TIME)
        self.assertEqual(same, updated)

    def test_same_hash_new_tag_retags_without_changing_result(self) -> None:
        updated = vt.update_readme_text(
            SAMPLE_README, "v1.2.3", SHA, CLEAN_STATS, SCAN_TIME
        )
        retagged = vt.update_readme_text(
            updated, "v1.2.4", SHA, {"malicious": 99}, SCAN_TIME
        )
        self.assertIn("Latest release **v1.2.4**", retagged)
        self.assertNotIn("Latest release **v1.2.3**", retagged)
        self.assertIn("out of 78 engines", retagged)
        self.assertIn(f"{vt.REPORT_BASE}{SHA}", retagged)
        self.assertEqual(
            vt.readme_section(retagged).replace("v1.2.4", "v1.2.3"),
            vt.readme_section(updated),
        )

    def test_recorded_hash_without_result_line_raises(self) -> None:
        broken = SAMPLE_README.replace(
            "No VirusTotal result has been recorded yet.", f"Recorded hash: {SHA}."
        )
        with self.assertRaises(vt.VirusTotalError):
            vt.update_readme_text(broken, "v1.2.4", SHA, CLEAN_STATS, SCAN_TIME)

    def test_missing_or_misordered_markers_raise(self) -> None:
        with self.assertRaises(vt.VirusTotalError):
            vt.update_readme_text("# No markers", "v1.0.0", SHA, CLEAN_STATS)
        with self.assertRaises(vt.VirusTotalError):
            vt.update_readme_text(
                "<!-- virustotal:end -->\n<!-- virustotal:start -->",
                "v1.0.0",
                SHA,
                CLEAN_STATS,
            )
        with self.assertRaises(vt.VirusTotalError):
            vt.update_readme_text(
                SAMPLE_README.replace(
                    "<!-- virustotal:start -->",
                    "<!-- virustotal:start -->\n<!-- virustotal:start -->",
                ),
                "v1.0.0",
                SHA,
                CLEAN_STATS,
            )

    def test_invalid_tag_is_rejected(self) -> None:
        with self.assertRaises(vt.VirusTotalError):
            vt.format_result("v1.0.0](https://example.com)", SHA, CLEAN_STATS)

    def test_retry_delay_is_clamped(self) -> None:
        self.assertEqual(vt.retry_delay("45"), 45)
        self.assertEqual(vt.retry_delay(None), 60)
        self.assertEqual(vt.retry_delay("9999"), 120)
        self.assertEqual(vt.retry_delay("not-a-number"), 60)


class MainAndApiTests(unittest.TestCase):
    def test_main_skips_without_key_when_same_release_hash_is_recorded(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            root = pathlib.Path(temp)
            asset_bytes = b"synthetic release bytes"
            asset = root / "ferrite.exe"
            asset.write_bytes(asset_bytes)
            digest = hashlib.sha256(asset_bytes).hexdigest()
            readme = root / "README.md"
            readme.write_text(
                vt.update_readme_text(
                    SAMPLE_README, "v1.2.3", digest, CLEAN_STATS, SCAN_TIME
                ),
                encoding="utf-8",
            )
            before = readme.read_text(encoding="utf-8")
            with mock.patch.dict(os.environ, {"VT_API_KEY": ""}):
                code = vt.main(
                    ["--asset", str(asset), "--tag", "v1.2.3", "--readme", str(readme)]
                )
            self.assertEqual(code, 0)
            self.assertEqual(readme.read_text(encoding="utf-8"), before)

    def test_main_retags_without_key_when_hash_matches_new_release(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            root = pathlib.Path(temp)
            asset_bytes = b"synthetic release bytes"
            asset = root / "ferrite.exe"
            asset.write_bytes(asset_bytes)
            digest = hashlib.sha256(asset_bytes).hexdigest()
            readme = root / "README.md"
            readme.write_text(
                vt.update_readme_text(
                    SAMPLE_README, "v1.2.3", digest, CLEAN_STATS, SCAN_TIME
                ),
                encoding="utf-8",
            )
            output = io.StringIO()
            with mock.patch.dict(os.environ, {"VT_API_KEY": ""}), contextlib.redirect_stdout(
                output
            ):
                code = vt.main(
                    ["--asset", str(asset), "--tag", "v1.2.4", "--readme", str(readme)]
                )
            self.assertEqual(code, 0)
            updated = readme.read_text(encoding="utf-8")
            self.assertIn("Latest release **v1.2.4**", updated)
            self.assertNotIn("Latest release **v1.2.3**", updated)
            self.assertIn(f"{vt.REPORT_BASE}{digest}", updated)
            self.assertIn("without re-uploading", output.getvalue())

    def test_main_rejects_missing_and_oversize_asset(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            root = pathlib.Path(temp)
            readme = root / "README.md"
            readme.write_text(SAMPLE_README, encoding="utf-8")
            missing = root / "missing.exe"
            stderr = io.StringIO()
            with contextlib.redirect_stderr(stderr):
                code = vt.main(
                    ["--asset", str(missing), "--tag", "v1.2.3", "--readme", str(readme)]
                )
            self.assertEqual(code, 1)
            self.assertIn("not found", stderr.getvalue())

            asset = root / "ferrite.exe"
            asset.write_bytes(b"123456789")
            stderr = io.StringIO()
            with mock.patch.object(vt, "MAX_DIRECT_UPLOAD_BYTES", 8), contextlib.redirect_stderr(
                stderr
            ):
                code = vt.main(
                    ["--asset", str(asset), "--tag", "v1.2.3", "--readme", str(readme)]
                )
            self.assertEqual(code, 1)
            self.assertIn("larger than 32 MB", stderr.getvalue())

    def test_main_fails_without_key_for_new_hash(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            root = pathlib.Path(temp)
            asset = root / "ferrite.exe"
            asset.write_bytes(b"new synthetic release bytes")
            readme = root / "README.md"
            readme.write_text(SAMPLE_README, encoding="utf-8")
            stderr = io.StringIO()
            with mock.patch.dict(os.environ, {"VT_API_KEY": ""}), contextlib.redirect_stderr(
                stderr
            ):
                code = vt.main(
                    ["--asset", str(asset), "--tag", "v1.2.3", "--readme", str(readme)]
                )
            self.assertEqual(code, 1)
            self.assertIn("VT_API_KEY", stderr.getvalue())
            self.assertEqual(readme.read_text(encoding="utf-8"), SAMPLE_README)

    def test_submit_file_sends_multipart_and_returns_analysis_id(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            asset = pathlib.Path(temp) / "ferrite.exe"
            asset.write_bytes(b"fake-exe-body")
            with mock.patch.object(
                vt, "api_json", return_value={"data": {"id": "analysis-1"}}
            ) as mocked:
                analysis_id = vt.submit_file(asset, "test-key")
            self.assertEqual(analysis_id, "analysis-1")
            args, kwargs = mocked.call_args
            self.assertEqual(args[0], f"{vt.API_BASE}/files")
            self.assertEqual(args[1], "test-key")
            self.assertIn(b'name="file"; filename="ferrite.exe"', kwargs["data"])
            self.assertIn(b"fake-exe-body", kwargs["data"])
            self.assertTrue(kwargs["content_type"].startswith("multipart/form-data; boundary="))

    def test_wait_for_analysis_polls_until_completed(self) -> None:
        responses = [
            {"data": {"attributes": {"status": "in-progress"}}},
            {
                "data": {
                    "attributes": {
                        "status": "completed",
                        "stats": CLEAN_STATS,
                        "date": SCAN_TIME,
                    }
                }
            },
        ]
        with mock.patch.object(vt, "api_json", side_effect=responses) as mocked, mock.patch.object(
            vt, "POLL_INTERVAL_SECONDS", 0
        ):
            stats, timestamp = vt.wait_for_analysis("id/with+chars", "test-key")
        self.assertEqual(stats, CLEAN_STATS)
        self.assertEqual(timestamp, SCAN_TIME)
        self.assertEqual(mocked.call_count, 2)
        self.assertEqual(
            mocked.call_args_list[0].args[0],
            f"{vt.API_BASE}/analyses/id%2Fwith%2Bchars",
        )

    def test_wait_for_analysis_times_out(self) -> None:
        with mock.patch.object(
            vt,
            "api_json",
            return_value={"data": {"attributes": {"status": "queued"}}},
        ), mock.patch.object(vt, "ANALYSIS_TIMEOUT_SECONDS", 0):
            with self.assertRaises(vt.VirusTotalError) as raised:
                vt.wait_for_analysis("analysis-1", "test-key")
        self.assertIn("did not finish", str(raised.exception))

    def test_api_json_retries_rate_limit_with_retry_after(self) -> None:
        calls: list[str] = []
        seen_headers: list[dict[str, str]] = []

        class Handler(http.server.BaseHTTPRequestHandler):
            def log_message(self, format: str, *args: object) -> None:
                pass

            def do_GET(self) -> None:
                calls.append(self.path)
                seen_headers.append(
                    {key.lower(): value for key, value in self.headers.items()}
                )
                if len(calls) == 1:
                    body = b'{"error":{"code":"QuotaExceededError"}}'
                    self.send_response(429)
                    self.send_header("Retry-After", "7")
                else:
                    body = b'{"data":{"id":"ok"}}'
                    self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

        with _MockServer(Handler) as server, mock.patch.object(
            vt.time, "sleep"
        ) as sleep, contextlib.redirect_stdout(io.StringIO()):
            payload = vt.api_json(f"{server.base}/api/v3/analyses/x", "test-secret-key")
        self.assertEqual(payload, {"data": {"id": "ok"}})
        self.assertEqual(len(calls), 2)
        self.assertEqual(len(seen_headers), 2)
        for headers in seen_headers:
            self.assertEqual(headers.get("x-apikey"), "test-secret-key")
            self.assertEqual(headers.get("accept"), "application/json")
            self.assertEqual(headers.get("user-agent"), "Ferrite-release-workflow")
        sleep.assert_called_once_with(7)

    def test_api_json_reports_http_error_without_key(self) -> None:
        calls: list[str] = []

        class Handler(http.server.BaseHTTPRequestHandler):
            def log_message(self, format: str, *args: object) -> None:
                pass

            def do_GET(self) -> None:
                calls.append(self.path)
                body = b'{"error":{"code":"Wrong credentials","message":"Check your key"}}'
                self.send_response(401)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

        with _MockServer(Handler) as server:
            with self.assertRaises(vt.VirusTotalError) as raised:
                vt.api_json(f"{server.base}/api/v3/files", "test-secret-key")
        message = str(raised.exception)
        self.assertIn("HTTP 401", message)
        self.assertIn("Wrong credentials", message)
        self.assertNotIn("test-secret-key", message)
        self.assertEqual(len(calls), 1)

    def test_api_json_refuses_redirect_without_following(self) -> None:
        calls: list[str] = []

        class Handler(http.server.BaseHTTPRequestHandler):
            def log_message(self, format: str, *args: object) -> None:
                pass

            def do_GET(self) -> None:
                calls.append(self.path)
                if self.path == "/api/v3/start":
                    self.send_response(302)
                    self.send_header("Location", "/api/v3/other")
                    self.send_header("Content-Length", "0")
                    self.end_headers()
                    return
                body = b'{"data":{}}'
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

        with _MockServer(Handler) as server:
            with self.assertRaises(vt.VirusTotalError) as raised:
                vt.api_json(f"{server.base}/api/v3/start", "test-secret-key")
        message = str(raised.exception)
        self.assertIn("HTTP 302", message)
        self.assertIn("Unexpected redirect", message)
        self.assertNotIn("test-secret-key", message)
        self.assertEqual(calls, ["/api/v3/start"])

    def test_main_uploads_and_updates_readme_against_local_mock(self) -> None:
        captured: dict[str, object] = {}

        class Handler(http.server.BaseHTTPRequestHandler):
            def log_message(self, format: str, *args: object) -> None:
                pass

            def do_POST(self) -> None:
                length = int(self.headers.get("Content-Length", "0"))
                captured["upload_path"] = self.path
                captured["upload_key"] = self.headers.get("x-apikey")
                captured["upload_body"] = self.rfile.read(length)
                body = json.dumps({"data": {"id": "analysis/test+1"}}).encode()
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            def do_GET(self) -> None:
                captured.setdefault("poll_paths", []).append(self.path)
                if self.path.startswith("/api/v3/files/"):
                    payload = {
                        "data": {
                            "attributes": {
                                "last_analysis_results": {
                                    "Trapmine": {
                                        "category": "malicious",
                                        "result": "Malicious.moderate.ml.score",
                                    }
                                }
                            }
                        }
                    }
                else:
                    payload = {
                        "data": {
                            "attributes": {
                                "status": "completed",
                                "stats": CLEAN_STATS,
                                "date": SCAN_TIME,
                            }
                        }
                    }
                body = json.dumps(payload).encode()
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            with tempfile.TemporaryDirectory() as temp:
                root = pathlib.Path(temp)
                asset = root / "ferrite.exe"
                asset.write_bytes(b"mock-release-exe")
                readme = root / "README.md"
                readme.write_text(SAMPLE_README, encoding="utf-8")
                base = f"http://127.0.0.1:{server.server_address[1]}/api/v3"
                output = io.StringIO()
                with mock.patch.object(vt, "API_BASE", base), mock.patch.object(
                    vt, "POLL_INTERVAL_SECONDS", 0
                ), mock.patch.dict(
                    os.environ, {"VT_API_KEY": "test-secret-key"}
                ), contextlib.redirect_stdout(
                    output
                ), contextlib.redirect_stderr(
                    output
                ):
                    code = vt.main(
                        [
                            "--asset",
                            str(asset),
                            "--tag",
                            "v1.2.3",
                            "--readme",
                            str(readme),
                        ]
                    )
                self.assertEqual(code, 0)
                updated = readme.read_text(encoding="utf-8")
                self.assertIn("Latest release **v1.2.3**", updated)
                self.assertIn(f"{vt.REPORT_BASE}", updated)
                self.assertIn("```mermaid", updated)
                self.assertIn("| Trapmine | Malicious | `Malicious.moderate.ml.score` |", updated)
                self.assertNotIn("test-secret-key", output.getvalue())
                self.assertNotIn("test-secret-key", updated)
        finally:
            server.shutdown()
            server.server_close()
            thread.join(timeout=5)

        self.assertEqual(captured.get("upload_path"), "/api/v3/files")
        self.assertEqual(captured.get("upload_key"), "test-secret-key")
        upload_body = captured.get("upload_body")
        self.assertIsInstance(upload_body, bytes)
        self.assertIn(b'mock-release-exe', upload_body)
        self.assertIn(b'name="file"; filename="ferrite.exe"', upload_body)
        self.assertIn("/api/v3/analyses/analysis%2Ftest%2B1", captured.get("poll_paths", []))


SCRIPTS_DIR = str(SCRIPT.parent)
if SCRIPTS_DIR not in sys.path:
    sys.path.insert(0, SCRIPTS_DIR)
import virustotal_test_scan as vt_scan


class TestScanTests(unittest.TestCase):
    def test_collect_variants_sorts_and_skips_incomplete_folders(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            root = pathlib.Path(temp)
            (root / "no-lto").mkdir()
            (root / "no-lto" / "ferrite.exe").write_bytes(b"b")
            (root / "baseline").mkdir()
            (root / "baseline" / "ferrite.exe").write_bytes(b"a")
            (root / "empty").mkdir()
            (root / "stray.txt").write_text("x", encoding="utf-8")
            variants = vt_scan.collect_variants(root)
        self.assertEqual([name for name, _ in variants], ["baseline", "no-lto"])

    def test_format_variant_result_lists_counts_and_engines(self) -> None:
        stats = {"malicious": 1, "suspicious": 0, "undetected": 70, "timeout": 3}
        engines = [
            {
                "engine": "Trapmine",
                "category": "malicious",
                "result": "malicious.moderate.ml.score",
            },
            {
                "engine": "Odd|Engine",
                "category": "malicious",
                "result": "Trojan|Test`Label",
            },
        ]
        line = vt_scan.format_variant_result("no-strip", 1234, SHA, stats, engines)
        self.assertIn("variant no-strip: 1234 bytes", line)
        self.assertIn(f"SHA-256 {SHA}", line)
        self.assertIn("1 malicious / 0 suspicious of 74 engines", line)
        self.assertIn("Trapmine (malicious.moderate.ml.score)", line)
        self.assertIn("Odd\\|Engine (Trojan\\|Test'Label)", line)
        self.assertIn(f"{vt.REPORT_BASE}{SHA}", line)
        self.assertIn("no engine flagged this file", vt_scan.flagged_summary([]))
        self.assertIn("unavailable", vt_scan.flagged_summary(None))

    def test_main_uploads_each_variant_and_writes_summary(self) -> None:
        captured: dict[str, list[bytes]] = {"uploads": []}

        class Handler(http.server.BaseHTTPRequestHandler):
            def log_message(self, format: str, *args: object) -> None:
                return

            def _json(self, payload: dict) -> None:
                body = json.dumps(payload).encode()
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            def do_POST(self) -> None:
                length = int(self.headers.get("Content-Length", "0"))
                captured["uploads"].append(self.rfile.read(length))
                self._json({"data": {"id": "analysis/test-1"}})

            def do_GET(self) -> None:
                if self.path.startswith("/api/v3/files/"):
                    self._json(
                        {
                            "data": {
                                "attributes": {
                                    "last_analysis_results": {
                                        "Trapmine": {
                                            "category": "malicious",
                                            "result": "malicious.moderate.ml.score",
                                        }
                                    }
                                }
                            }
                        }
                    )
                else:
                    self._json(
                        {
                            "data": {
                                "attributes": {
                                    "status": "completed",
                                    "stats": {"malicious": 1, "undetected": 73},
                                    "date": SCAN_TIME,
                                }
                            }
                        }
                    )

        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            with tempfile.TemporaryDirectory() as temp:
                root = pathlib.Path(temp)
                artifacts = root / "artifacts"
                for name in ("baseline", "no-strip"):
                    (artifacts / name).mkdir(parents=True)
                    (artifacts / name / "ferrite.exe").write_bytes(f"exe-{name}".encode())
                summary = root / "summary.md"
                base = f"http://127.0.0.1:{server.server_address[1]}/api/v3"
                output = io.StringIO()
                with mock.patch.object(vt_scan.vt, "API_BASE", base), mock.patch.object(
                    vt_scan.vt, "POLL_INTERVAL_SECONDS", 0
                ), mock.patch.object(vt_scan, "BETWEEN_UPLOAD_SECONDS", 0), mock.patch.dict(
                    os.environ, {"VT_API_KEY": "test-secret-key"}
                ), contextlib.redirect_stdout(output), contextlib.redirect_stderr(output):
                    code = vt_scan.main(
                        ["--artifacts", str(artifacts), "--summary", str(summary)]
                    )
                text = summary.read_text(encoding="utf-8")
        finally:
            server.shutdown()
            server.server_close()
            thread.join(timeout=5)

        self.assertEqual(code, 0)
        self.assertEqual(len(captured["uploads"]), 2)
        self.assertIn(b"exe-baseline", captured["uploads"][0])
        self.assertIn(b"exe-no-strip", captured["uploads"][1])
        self.assertIn("- variant baseline:", text)
        self.assertIn("- variant no-strip:", text)
        self.assertIn("1 malicious / 0 suspicious of 74 engines", text)
        self.assertIn("Trapmine (malicious.moderate.ml.score)", text)
        self.assertNotIn("test-secret-key", output.getvalue())
        self.assertNotIn("test-secret-key", text)


if __name__ == "__main__":
    unittest.main()
