#!/usr/bin/env python3
"""Capture repeatable QEMU harness wall-time samples for both supported ARM profiles.

This measures the complete host-side build-independent QEMU run harness duration.
It is not a kernel boot-time, throughput, latency, or physical-hardware benchmark.
"""
from __future__ import annotations

import argparse
import csv
import json
import os
import platform
import subprocess
import sys
import time
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
DIST = ROOT / "dist"
OUT = DIST / "benchmarks"


def command_output(args: list[str]) -> str:
    try:
        result = subprocess.run(args, cwd=ROOT, text=True, capture_output=True, check=True)
        return (result.stdout or result.stderr).strip()
    except (OSError, subprocess.CalledProcessError) as exc:
        return f"unavailable: {exc}"


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--samples", type=int, default=10)
    parser.add_argument("--arch", choices=("all", "aarch64", "armv7"), default="all")
    args = parser.parse_args()
    if not 1 <= args.samples <= 100:
        parser.error("--samples must be between 1 and 100")

    OUT.mkdir(parents=True, exist_ok=True)
    arches = ("aarch64", "armv7") if args.arch == "all" else (args.arch,)
    commit = command_output(["git", "rev-parse", "HEAD"])
    metadata = {
        "timestamp_utc": datetime.now(timezone.utc).isoformat(),
        "commit": commit,
        "runner_platform": platform.platform(),
        "python": sys.version,
        "qemu_aarch64": command_output(["qemu-system-aarch64", "--version"]),
        "qemu_arm": command_output(["qemu-system-arm", "--version"]),
        "profiles": {
            "aarch64": "QEMU virt, cortex-a53, 256 MiB, GICv2, single CPU",
            "armv7": "QEMU virt, cortex-a7, 256 MiB, GICv2, single CPU",
        },
        "metric": "host_wall_clock_run_harness_ms",
        "metric_limit": (
            "Includes QEMU process startup, guest finite service-test run, "
            "serial log handling and run.sh checks. Not kernel boot latency."
        ),
        "samples_per_architecture": args.samples,
    }
    (OUT / "metadata.json").write_text(json.dumps(metadata, indent=2) + "\n", encoding="utf-8")

    failures = 0
    with (OUT / "samples.csv").open("w", newline="", encoding="utf-8") as stream:
        writer = csv.DictWriter(
            stream,
            fieldnames=("commit", "architecture", "sample", "elapsed_ms", "exit_code", "selftest_pass"),
        )
        writer.writeheader()
        for arch in arches:
            for sample in range(1, args.samples + 1):
                env = os.environ.copy()
                env["NEBULA_SERVICE_TEST"] = "1"
                env["QEMU_LOG_NAME"] = f"benchmark-{arch}-{sample:02d}.log"
                start = time.perf_counter()
                try:
                    result = subprocess.run(
                        ["bash", "run.sh", arch],
                        cwd=ROOT,
                        env=env,
                        text=True,
                        stdout=subprocess.PIPE,
                        stderr=subprocess.STDOUT,
                        timeout=105,
                        check=False,
                    )
                    exit_code = result.returncode
                    output = result.stdout
                except subprocess.TimeoutExpired as exc:
                    exit_code = 124
                    captured = exc.stdout or ""
                    output = captured.decode(errors="replace") if isinstance(captured, bytes) else captured
                elapsed_ms = round((time.perf_counter() - start) * 1000, 3)
                passed = exit_code == 0 and "NEBULA-MOBILE SELFTEST: PASS" in output
                log_path = OUT / f"{arch}-{sample:02d}.log"
                log_path.write_text(output, encoding="utf-8", errors="replace")
                writer.writerow({
                    "commit": commit,
                    "architecture": arch,
                    "sample": sample,
                    "elapsed_ms": elapsed_ms,
                    "exit_code": exit_code,
                    "selftest_pass": str(passed).lower(),
                })
                stream.flush()
                print(f"{'PASS' if passed else 'FAIL'} {arch} sample={sample} elapsed_ms={elapsed_ms}")
                if not passed:
                    failures += 1

    print(f"benchmark samples complete; failures={failures}; artifacts={OUT}")
    return 1 if failures else 0


if __name__ == "__main__":
    raise SystemExit(main())
