# Nebula Mobile

Nebula Mobile is an experimental operating-system implementation. **Rust `no_std` is the authoritative bare-metal kernel**. Zig implements the separately built userspace, service/runtime, storage, networking, graphics, input and application layers. Assembly is restricted to architecture entry, exception vectors, context switching and privilege transitions.

**Architectures:** AArch64 (primary) and ARMv7-A (compatibility).  
**Qualification platform:** QEMU `virt`. No physical-device support is claimed.

## Kernel and process foundation

- Validated FDT handoff and bounded discovery of RAM banks, reserved regions, CPUs, PSCI, GICv2, PL011 and VirtIO-MMIO devices.
- Managed frame pool, boot reservations, generational owner-bound leases and bounded shared-frame lifetime.
- Dynamically owned AArch64 and ARMv7-A page-table frames, checked address-space map/unmap/protect operations, shared mappings and intermediate-table reclamation, within documented fixed-capacity registries.
- Page-by-page user-range validation, bounded syscall copy-in/copy-out and architecture-specific recoverable user-copy fault handling.
- Fixed-capacity priority scheduler, architecture context switching, EL0/PL0 transitions, generation-tagged process IDs, ELF32/ELF64 validation and page-backed process loading.
- Parent/child spawn, blocking/nonblocking wait and IPC; process-owned file, device and IPC capabilities with rights attenuation, duplication, transfer, revocation and direct-child lifecycle control.
- GICv2 interrupt registration/dispatch, architectural timer, monotonic timekeeping, bounded deadlines and deferred work.
- A bounded driver registry with resource-claim validation and lifecycle tracking for supported VirtIO devices.

The kernel remains single-core: SMP execution is disabled and GICv3 is unsupported.

## Storage and filesystems

The QEMU boot path probes the configured VirtIO block device and mounts an existing validated NebulaFS v1 or FAT32 volume through `NebulaVfs`. ABI v1 file operations include open/create, read, write, seek, close and directory enumeration. AArch64 and ARMv7-A QEMU tests exercise retained volumes across reboot and cross-architecture mounts.

VirtIO block negotiates VIRTIO_BLK_F_FLUSH only when advertised and submits a real flush request; unsupported devices return Unsupported rather than false success. The QEMU harness requires a completed flush barrier. This is not a journaled, crash-atomic storage stack: arbitrary power-loss durability and physical-media qualification are not claimed.

## Networking

The QEMU VirtIO network path performs initial DHCP discovery, bounded Ethernet frame send/receive through capability-checked syscalls, and gateway ARP probes. The kernel retains lease duration and DHCP server identity. The resident Zig network service tracks T1 renewal, T2 rebinding and lease expiry; it validates ACK/NAK replies and updates the kernel lease through a network-WRITE-authorized syscall. NAK or expiry pauses network traffic rather than continuing with a stale address. Full DHCP rediscovery after expiry remains open. The Zig network layer includes IPv4/UDP/DNS parsing and a bounded UDP endpoint table; QEMU qualification exercises a single UDP/DNS transaction.

The Zig TCP module includes a bounded active-open/stream state machine with sequence validation, receive buffering, FIN/TIME_WAIT handling and finite retransmission. The K10 resident network worker drives session RX/TX and timeout handling over the capability-checked Ethernet syscalls; QEMU requires a live SYN/RST exchange and bounded session cleanup on both architectures. This is TCP control-packet integration, not an established external TCP stream: stream-write, listen/accept, congestion control and a general socket syscall API remain open. Wi-Fi, DHCP rediscovery after expiry, a general concurrent network stack and physical NIC support also remain open. Dedicated QEMU recovery builds inject network TX and block read timeouts, then require checked reset, DMA revocation, queue rebuild and a successful new operation without replaying the ambiguous request.

## Graphics and input

- VirtIO GPU 2D scanout is integrated with the Zig software compositor through capability-checked ABI v1 syscall 31. The kernel retains framebuffer and DMA ownership.
- VirtIO input keyboard/pointer queues deliver validated events through ABI v1 syscall 27 to a process-isolated input broker; the broker routes events to the resident system UI.
- The system UI service owns an attenuated GPU write capability and maintains bounded status scanout frames. The runtime service owns a bounded application-manifest registry.
- Input recovery is per-device: a dedicated QEMU qualification build injects one malformed used-ring completion after the real KEY_A event, then requires reset-before-DMA-revocation, queue rebuild and continued polling. Physical keyboard/touchscreen qualification remains open.

There is no accelerated 3D, multiple-display support, complete gesture/layout/input stack or physical display/input qualification. Dedicated QEMU builds deterministically exercise GPU, network TX, block read and input queue-fault recovery; this does not establish physical hardware recovery.

## Zig userspace

Zig 0.13.0 is pinned in hosted workflows; Rust 1.88.0 is pinned in `rust-toolchain.toml`. Zig provides the user ABI/runtime, service manager and boot supervisor, storage/VFS abstractions, hardware registry, compositor/window model, input service, network protocol/UDP endpoint modules, bounded TCP protocol state, signed package validation and transactional installer interfaces.

The boot supervisor launches a resident four-service graph: runtime, network, input broker and system UI. Services have declared dependencies, least-privilege device grants, heartbeats, nonblocking child polling, bounded crash restart, parent-only hung-child termination and reverse-order shutdown. The kernel now provides additive ABI v1 syscall 37 for capability-checked, file-backed static ELF execution; the runtime service can launch and supervise direct child applications. Filesystem QEMU profiles seed a tiny architecture-native ELF and require a successful launch/exit marker. K11 adds a six-slot persistent package catalog with dual payload/index/catalog recovery, root-signed publisher bundles, and a PackageManager API that verifies Ed25519 signatures before install and revalidates stored packages before launch. The release owner must supply the immutable root public key; no private signing key is embedded. NebulaFS v1 limits individual files to 2 KiB, so larger NBLPKG2 packages require FAT32. A user-facing package store/launcher and production trust-root configuration remain open.

## Hosted verification

GitHub Actions runs Rust formatting, host tests and Clippy; Zig formatting and host tests; AArch64 and ARMv7-A builds; QEMU boot and acceptance tests; negotiated block flush checks; filesystem persistence and file-backed app execution; Zig userspace/ABI validation; and resident-service heartbeat, crash-restart, hung-worker watchdog, input-broker and system-UI qualification. A queued, pending, cancelled or stale workflow is not a passing result. Use the current pull request's checks for the exact code head.

For developers who already have the pinned toolchains, build the finite QEMU qualification image first:

```sh
NEBULA_SERVICE_TEST=1 ./build.sh all
./run.sh aarch64
./run.sh armv7
./matrix.sh
cargo test --locked --lib --tests
zig build user-tests
zig build storage-tests
zig build platform-tests
zig build network-tests
zig build runtime-tests
zig build app-tests
zig build integration-tests
```

## Experimental Zig kernel bring-up

`build.zig` retains a historical Zig freestanding bring-up target for experiments and legacy host tests. It is **not** the production kernel and is not part of the Rust boot path.

## Release status

**Nebula Mobile is not release ready.** K8 integrates resident process-isolated services and QEMU-qualified restart/watchdog/shutdown behavior. K9 adds file-backed static ELF execution, a runtime app lifecycle backend, Ed25519-authenticated package validation, a transactional installer contract, a bounded TCP state machine and a negotiated VirtIO flush barrier. K10 connects TCP control-packet processing to the resident network service and qualifies a live QEMU SYN/RST exchange. K11 adds persistent package storage/trust-bundle APIs and DHCP renewal/rebinding/expiry handling on the documented QEMU profiles. Remaining release gates include configuring the production trust-root key, DHCP rediscovery after expiry, established TCP stream I/O and socket APIs, crash-consistent filesystem metadata, long-duration stress/security campaigns, reproducible performance baselines, release-image verification and independent security review. Physical-device/SoC qualification remains a separate board-port gate; QEMU results do not establish hardware readiness.
