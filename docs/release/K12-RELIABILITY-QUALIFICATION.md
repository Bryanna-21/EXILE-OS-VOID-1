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

## Process, memory, IPC and service stress increment

The integrated stress branch adds deterministic host and guest coverage without changing the ABI or claiming SMP safety:

- The IPC ring-buffer test performs 4,096 full-capacity enqueue/dequeue batches (16,384 messages), checks FIFO order and sender identity, verifies full-queue rejection, and confirms empty state after each batch.
- The frame-pool test performs 512 shared-lease lifecycles, checks that a shared frame remains allocated until the final owner releases it, rejects stale lease tokens, and verifies the free-frame count returns to its exact baseline after every cycle.
- The Zig service-manager test consumes a 64-retry failure budget, checks each retry count, and verifies the service enters the terminal failed state rather than retrying indefinitely.
- The AArch64 and ARMv7-A guest self-test increases parent/child IPC process churn from 16 to 64 complete spawn, exchange, wait and reap lifecycles, with the free-frame count required to return to baseline.

These are bounded regression workloads, not a substitute for an extended multi-hour soak or physical-board qualification. Existing single-core/IRQ-masked synchronization constraints remain unchanged. The QEMU run must pass on both architectures at the exact tested commit before this increment is considered qualified.