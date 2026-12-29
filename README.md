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
- Parent/child spawn, wait/reap and bounded IPC; process-owned file, device and IPC capabilities with explicit rights, revocation and restricted transfer.
- GICv2 interrupt registration/dispatch, architectural timer, monotonic timekeeping, bounded deadlines and deferred work.
- A bounded driver registry with resource-claim validation and lifecycle tracking for supported VirtIO devices.

The kernel remains single-core: SMP execution is disabled and GICv3 is unsupported.

## Storage and filesystems

The QEMU boot path probes the configured VirtIO block device and mounts an existing validated NebulaFS v1 or FAT32 volume through `NebulaVfs`. ABI v1 file operations include open/create, read, write, seek, close and directory enumeration. AArch64 and ARMv7-A QEMU tests exercise retained volumes across reboot and cross-architecture mounts.

This is not a journaled, crash-atomic storage stack. VirtIO block requests use a bounded serialized polling queue; flush barriers, power-loss durability and physical-media qualification are not claimed.

## Networking

The QEMU VirtIO network path performs DHCP discovery, bounded Ethernet frame send/receive through capability-checked syscalls, and a gateway ARP round trip. The Zig network layer includes IPv4/UDP/DNS parsing and a bounded UDP endpoint table; QEMU qualification exercises a single UDP/DNS transaction.

TCP connection/stream support, Wi-Fi, DHCP renewal, a general concurrent network stack and physical NIC support are not implemented. Dedicated QEMU recovery builds inject a post-notify network TX timeout and block read timeout, then require checked reset, DMA revocation, queue rebuild and a successful new operation without replaying the ambiguous request.

## Graphics and input

- VirtIO GPU 2D scanout is integrated with the Zig software compositor through capability-checked ABI v1 syscall 31. The kernel retains framebuffer and DMA ownership.
- VirtIO input keyboard/pointer queues deliver validated events to Zig init through ABI v1 syscall 27.
- Input recovery is per-device: a dedicated QEMU qualification build injects one malformed used-ring completion after the real KEY_A event, then requires reset-before-DMA-revocation, queue rebuild and continued polling. Physical keyboard/touchscreen qualification remains open.

There is no accelerated 3D, multiple-display support, complete gesture/layout/input stack or physical display/input qualification. Dedicated QEMU builds deterministically exercise GPU, network TX, block read and input queue-fault recovery; this does not establish physical hardware recovery.

## Zig userspace

Zig 0.13.0 is pinned in hosted workflows; Rust 1.88.0 is pinned in `rust-toolchain.toml`. Zig provides the user ABI/runtime, service manager and boot supervisor, storage/VFS abstractions, hardware registry, compositor/window model, input service, network protocol/UDP endpoint modules and application foundations.

The boot supervisor currently qualifies short-lived worker launch, IPC handshakes and wait/reap. It is not yet a persistent production service manager. Several Zig modules remain host-tested abstractions rather than independent long-running services.

## Hosted verification

GitHub Actions runs Rust formatting, host tests and Clippy; Zig formatting and host tests; AArch64 and ARMv7-A builds; QEMU boot and acceptance tests; filesystem persistence checks; and Zig userspace/ABI validation. A queued, pending, cancelled or stale workflow is not a passing result. Use the current pull request's checks for the exact code head.

For developers who already have the pinned toolchains:

```sh
./build.sh all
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

**Nebula Mobile is not release ready.** Remaining gates include persistent production services and restart policy, storage crash consistency/flush semantics, broader network and input functionality, long-duration stress and security campaigns, reproducible performance baselines, independent security review and physical-device/SoC qualification.
