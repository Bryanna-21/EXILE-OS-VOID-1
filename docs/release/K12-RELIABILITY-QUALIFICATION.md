# K12 — Reliability and release qualification

**Branch:** `release/k12-reliability-qualification-2026-12-30`  
**Status:** qualification work in progress; not a release approval.

## Scope of this qualification increment

This branch adds deterministic tests around two existing release surfaces:

1. NBI packaging is tested as a reproducible artifact. The tests build AArch64 and ARMv7-A bundles twice and compare bytes, then exercise the verifier's rejection paths for payload corruption, truncation, trailing bytes, duplicate component names, overlapping ranges and architecture mismatch.
2. NebulaFS v1 receives a deterministic sector-write interruption matrix. The test simulates power loss after each possible successful data-sector write and remounts the resulting volume. It records the current on-disk contract rather than assuming an operation is atomic.

The image tests run in the Quality workflow. The NebulaFS interruption matrix runs with the existing Rust host test suite and therefore also runs in Host checks and ARM/QEMU qualification.

## Filesystem durability contract

NebulaFS v1 writes a file's four fixed data sectors in place and updates its inode record afterward. A power cut between those writes can leave a mixture of old and new file sectors while the old metadata remains mountable. The new test makes that behavior deterministic and visible.

FAT32 uses best-effort rollback for selected reported write failures, but it has no journal or power-loss-atomic metadata protocol. Neither filesystem may be described as crash-consistent, journaled, or power-loss atomic on the basis of ordinary reboot persistence tests.

The negotiated VirtIO block flush barrier only confirms that the device accepted and completed the flush request when that feature is advertised. It does not create filesystem transactions or guarantee behavior of physical media outside the tested device contract.

## Remaining K12 release gates

- A versioned, tested crash-consistency contract for each supported filesystem. If atomic replacement is required, implement an on-disk transaction/journal design with format-versioning and recovery tests; do not retrofit an incompatible layout silently.
- Deterministic interruption tests at metadata, allocation-table, directory and flush boundaries for FAT32, in addition to the NebulaFS v1 data-write matrix.
- Long-duration QEMU soak profiles covering process/address-space churn, frame pressure, IPC saturation, service restart budgets, block/network/device recovery and filesystem capacity.
- Reproducible performance measurements with commit, architecture, QEMU version, runner, sample count, raw data and explicit acceptance thresholds.
- Release-image build reproducibility, complete component verification, version/build metadata, checksum publication and documented rollback/recovery procedure.
- Independent security review and physical-board qualification remain separate gates and cannot be satisfied by hosted CI.

## Qualification rules

A cancelled, skipped, pending, stale or incomplete workflow is not a pass. Every claim must be tied to the exact tested branch head. A QEMU result applies only to the documented QEMU virt profile; it is not evidence of physical phone support.
