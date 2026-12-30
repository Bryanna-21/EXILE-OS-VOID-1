# K12 — Reproducible QEMU benchmark capture

## Purpose

The manual `.github/workflows/benchmark.yml` workflow builds both supported architectures and captures repeated, raw QEMU harness-duration samples. It is intended to establish a reproducible starting point before adding kernel-internal performance counters.

## Current measured quantity

`host_wall_clock_run_harness_ms` is measured around the complete `run.sh` process. It includes QEMU startup, the finite service-test guest run, serial output handling, and the harness assertions. It is **not** kernel entry-to-scheduler latency, context-switch latency, filesystem throughput, network throughput, frame time, or physical-device performance.

The workflow records the commit SHA, runner platform, Python version, QEMU versions, machine profile, sample count, each elapsed-time sample, exit status, and self-test result. It uploads raw per-sample output and the CSV/JSON metadata as a 90-day artifact.

## Execution

Run the workflow manually from the exact branch or commit to be measured. The default is ten samples for each of:
- AArch64: QEMU virt, Cortex-A53, 256 MiB, GICv2, one CPU.
- ARMv7-A: QEMU virt, Cortex-A7, 256 MiB, GICv2, one CPU.

The benchmark reuses the built `NEBULA_SERVICE_TEST=1` image and starts each sample with a fresh temporary disk, as provided by `run.sh`. Failed or timed-out samples make the workflow fail; they are not silently discarded.

## Interpretation and release boundary

Compare only runs with matching architecture, QEMU profile, runner/toolchain metadata and workload. Preserve raw samples; do not report only a best-case value. Any summary should include sample count, median, spread and failures.

These measurements are harness-level baseline evidence only. Release performance remains **not qualified** until the project adds kernel-internal timestamps/counters and reproducible workload-specific measurements with explicit acceptance thresholds. No physical-hardware inference is permitted.
