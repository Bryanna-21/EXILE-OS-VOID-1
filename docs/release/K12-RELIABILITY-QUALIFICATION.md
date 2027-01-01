# K12 — Reliability and release qualification

**Branch:** `release/k12-process-memory-ipc-stress-2026-12-30`  
**Status:** qualification work in progress; not a release approval.

## Scope of qualification

K12 now has deterministic qualification in four areas:

1. NBI packaging builds AArch64 and ARMv7-A bundles twice and compares bytes, then exercises verifier rejection paths for payload corruption, truncation, trailing bytes, duplicate component names, overlapping ranges and architecture mismatch.
2. NebulaFS v1 has a deterministic sector-write interruption matrix. It simulates power loss after each possible successful data-sector write and remounts the resulting volume, recording current on-disk behavior rather than assuming atomicity.
3. Rust host stress drives 4,096 real ProcessTable child lifecycles while repeatedly allocating/sharing/releasing managed frame leases, saturating/draining the bounded IPC queue and creating/revoking generation-tagged channel capabilities. It asserts that frame, queue, process and handle counts return to baseline.
4. Zig host stress exercises the real service Supervisor through one initial launch and eight bounded retries, verifying completed child IDs are cleared and restart exhaustion terminates the loop.

The Rust tests run in Host checks, Quality and the QEMU soak. The Zig tests run in Quality and the QEMU soak. The soak then builds both ARM targets, repeats the 15-profile QEMU boot matrix and repeats resident-service qualification.

See [K12 process, memory, IPC and service stress method](K12-PROCESS-MEMORY-IPC-STRESS.md) for exact test boundaries.

## Filesystem durability contract

NebulaFS v1 writes a file's four fixed data sectors in place and updates its inode record afterward. A power cut between those writes can leave a mixture of old and new file sectors while the old metadata remains mountable. The interruption test makes that behavior deterministic and visible.

FAT32 uses best-effort rollback for selected reported write failures, but it has no journal or power-loss-atomic metadata protocol. Neither filesystem may be described as crash-consistent, journaled, or power-loss atomic on the basis of ordinary reboot persistence tests.

The negotiated VirtIO block flush barrier only confirms that the device accepted and completed the flush request when that feature is advertised. It does not create filesystem transactions or guarantee behavior of physical media outside the tested device contract.

## Remaining K12 release gates

- Address-space create/map/unmap/destroy pressure with frame and page-table accounting, including target-side ARM/QEMU evidence. The live self-test now performs 64 parent/child dynamic-mapping lifecycle cycles per architecture and checks the managed-frame baseline; broader virtual-range fragmentation and multi-page pressure remain open.
- Guest-visible repeated process spawn/exit, IPC saturation and service crash/restart workloads through the actual syscall paths.
- A versioned, tested crash-consistency contract for each supported filesystem. If atomic replacement is required, implement an on-disk transaction/journal design with format-versioning and recovery tests; do not retrofit an incompatible layout silently.
Extend FAT32 qualification for VFAT sequences that cross sector/cluster boundaries and for rollback failures that affect multiple FAT sectors. The current deterministic sweeps cover the tested directory-chain expansion, cross-directory move, FSInfo update and stale-hint recovery cases, but remain fixture-specific.
- **Remaining storage qualification gaps:** cross-sector mirrored-FAT rollback failure behavior, ordering against a volatile/reordering device, torn-sector behavior, and real-device persistence semantics. The new block-layer tests establish only the software contract for a successful or failed flush barrier; they do not prove that a physical controller honors it.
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
## FAT32 power-cut operation matrix (host regression)

The FAT32 host suite now injects permanent write loss across representative multi-step operations and remounts the resulting media:

- **Directory creation:** interruption after allocation and directory-cluster initialization, before parent publication; the directory remains absent and the allocated cluster is an orphan.
- **File growth:** interruption after the new cluster is linked and the first data sector is written; the old file length and prefix remain readable, while the extra allocation remains attached beyond EOF.
- **File-growth cut-point sweep:** the host test first measures the operation's successful sector-write count, then replays it from clean media with power loss after every possible successful write count, remounting each image. Every interrupted case must retain the original visible length and readable prefix; the no-cut case must expose the complete payload. This sweep is specific to the tested fixture and operation.
- **VFAT cross-directory file move:** the test measures and sweeps every successful sector-write boundary while moving a long-name file between directories. Each remounted image must retain at least one valid source or destination name that reads the original payload; the no-cut case must contain only the destination. This covers the tested long-name fixture and does not claim every directory-expansion or multi-sector layout.
- **Rename:** the test sweeps every successful sector-write boundary, remounts each result and verifies that at least one valid name still reaches the original file data. A cut after destination publication may leave both names present.
- **Unlink:** the test sweeps every successful sector-write boundary and verifies that the removed name never reappears after remount. Partial FAT release can leave allocated space unreachable.
- **Truncate:** the test sweeps every successful sector-write boundary and verifies that the remounted directory entry remains empty. Partial FAT release can leave allocated space unreachable.
- **Directory creation:** the test sweeps every successful sector-write boundary and verifies that any published directory has valid `.` and `..` entries; an interrupted allocation may remain orphaned.
- **Flush:** a rejected flush is returned to the caller; successful sector writes followed by a flush error are not treated as durable.

- **Directory-chain expansion:** the root directory is filled to its cluster boundary, then a VFAT long-name create is replayed with a cut after every successful sector write. Each image is remounted; the pre-existing root entry must remain reachable, and the new name may appear only if its directory records were fully published. The test records possible orphan allocations or an extended empty directory chain rather than claiming rollback.
- **FSInfo interruption and stale-hint recovery:** allocation is interrupted at every successful sector-write boundary, including the advisory FSInfo update. After remount, the audit compares FSInfo with the primary FAT. When the primary FAT records a cluster as allocated but FSInfo still points at it, a subsequent allocation must consult the FAT and skip that cluster. FSInfo remains advisory; its counters can be stale after interruption.

These tests qualify only software-visible sector-write ordering against the in-memory BlockDevice simulator. They do not model torn sectors, volatile controller caches, reordering, real media, or physical power behavior. No journal, repair, or crash-atomicity guarantee is introduced.

## Guest-visible IPC round-trip increment

The AArch64 and ARMv7-A self-test now performs 64 parent/child process lifecycles, each with 16 sequenced request/reply exchanges through the real `SYS_SEND`/`SYS_RECV` ABI before wait/reap. It validates request ordering, response markers and final managed-frame accounting. The workload is bounded and single-CPU; it is not a concurrent IPC or SMP qualification.
