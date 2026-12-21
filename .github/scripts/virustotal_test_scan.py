#!/usr/bin/env python3
"""Upload manually built test-build executables to VirusTotal and print the results.

Only the main-branch test-build scan workflow runs this script. It uploads each
ferrite.exe built by that workflow run, waits for the analysis, and prints a
per-variant summary with detection counts, flagging engines, and SHA-256. It
never changes README.md or publishes releases. The API key comes from the
VT_API_KEY environment variable and is never printed.
"""

from __future__ import annotations

import argparse
import os
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import virustotal_release as vt

BETWEEN_UPLOAD_SECONDS = 15


def collect_variants(root: Path) -> list[tuple[str, Path]]:
    """Return (variant name, executable path) pairs sorted by variant name."""
    variants: list[tuple[str, Path]] = []
    for entry in sorted(root.iterdir(), key=lambda path: path.name.casefold()):
        exe = entry / "ferrite.exe"
        if entry.is_dir() and exe.is_file():
            variants.append((entry.name, exe))
    return variants


def flagged_summary(engine_results: list[dict[str, str]] | None) -> str:
    if engine_results is None:
        return "engine breakdown unavailable"
    if not engine_results:
        return "no engine flagged this file"
    items = []
    for item in engine_results:
        engine = vt.markdown_cell(item.get("engine"), 60) or "unknown engine"
        label = vt.markdown_cell(item.get("result"), 140) or "no label"
        items.append(f"{engine} ({label})")
    return "; ".join(items)


def format_variant_result(
    name: str,
    size: int,
    sha256: str,
    stats: dict,
    engine_results: list[dict[str, str]] | None,
) -> str:
    malicious = vt.stat_value(stats, "malicious")
    suspicious = vt.stat_value(stats, "suspicious")
    total = vt.scan_total(stats)
    return (
        f"variant {name}: {size} bytes, SHA-256 {sha256}, "
        f"{malicious} malicious / {suspicious} suspicious of {total} engines, "
        f"{flagged_summary(engine_results)}, report {vt.REPORT_BASE}{sha256}"
    )


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Upload test-build executables to VirusTotal and print the results."
    )
    parser.add_argument("--artifacts", type=Path, default=Path("artifacts"))
    parser.add_argument("--summary", type=Path, default=None)
    args = parser.parse_args(argv)

    try:
        if not args.artifacts.is_dir():
            raise vt.VirusTotalError(f"Artifact folder not found: {args.artifacts}.")
        variants = collect_variants(args.artifacts)
        if not variants:
            raise vt.VirusTotalError(
                f"No variant folders with ferrite.exe found in {args.artifacts}."
            )
        api_key = os.environ.get("VT_API_KEY", "").strip()
        if not api_key:
            raise vt.VirusTotalError(
                "VT_API_KEY is not set. Add a repository secret named VT_API_KEY with a "
                "VirusTotal API key, then re-run this workflow."
            )
        summary_lines = []
        for index, (name, exe) in enumerate(variants):
            size = exe.stat().st_size
            sha256 = vt.sha256_file(exe)
            print(
                f"Uploading variant {name} ({size} bytes, SHA-256 {sha256}) to VirusTotal...",
                flush=True,
            )
            if index:
                time.sleep(BETWEEN_UPLOAD_SECONDS)
            analysis_id = vt.submit_file(exe, api_key)
            stats, _timestamp = vt.wait_for_analysis(analysis_id, api_key)
            engine_results = vt.fetch_engine_results(sha256, api_key)
            line = format_variant_result(name, size, sha256, stats, engine_results)
            print(line, flush=True)
            summary_lines.append(f"- {line}")
        if args.summary is not None:
            args.summary.write_text("\n".join(summary_lines) + "\n", encoding="utf-8")
        return 0
    except vt.VirusTotalError as error:
        print(f"error: {error}", file=sys.stderr)
        return 1
    except OSError as error:
        print(f"error: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
