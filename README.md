# Nebula Mobile

Nebula Mobile is an experimental operating-system implementation. **The authoritative bare-metal kernel is Rust**; Zig implements freestanding userspace and the service, storage, networking, graphics, input and application foundations. Assembly is limited to architecture entry, exception, context and privilege-transition code.

**Targets:** AArch64 primary; ARMv7-A compatibility. **Integration platform:** QEMU `virt`.

## Implemented kernel foundation

- Rust `no_std` kernel boot for AArch64 and ARMv7-A.
- Bounded FDT discovery for RAM banks, reserved regions, CPUs, PSCI, GICv2, PL011 and VirtIO-MMIO topology.
- Managed frame pool with boot reservations and generational owner-bound leases in a static 2,048-entry lease store; process ELF pages are reclaimed through their recorded leases.
- Per-slot AArch64 and ARMv7 page tables with checked user-image leaf mapping, walking, unmapping, permission updates and translation invalidation.
- Page-by-page user buffer permission checks and bounded syscall copy-in/copy-out.
- GICv2 interrupt acknowledgement/EOI, shared interrupt registration, generic timer and monotonic timekeeping foundation.
- Fixed-capacity priority scheduler, architecture context switching, EL0/PL0 transitions, generation-tagged process IDs, parent-child spawn/wait/reap and bounded IPC.
- ELF32/ELF64 static executable validation and page-backed PT_LOAD loading, with process-owned frame leases.
- Syscall ABI v1, including UART writes, process operations, bounded IPC, one-page data mapping and VirtIO block sector read/write entry points.
- Process-scoped generational capabilities enforce explicit read/write rights on block-device syscalls; the embedded init receives the initial grant, child processes receive no implicit device authority, and exit/fault revokes grants.
- A bounded generic driver registry tracks up to 8 driver descriptors and 16 devices, matches VirtIO block, validates MMIO/IRQ resource claims and records probe/active/removal lifecycle states. The live QEMU VirtIO block driver is bound through this registry; network/GPU/input remain discovery-only.
- The kernel embeds and executes a separately built Zig init ELF in user mode. Init writes a serial marker and validates a QEMU block-sector read.

## Important kernel limitations

This is not yet a general-purpose or production-ready kernel. Page-table storage is still statically preallocated; dynamic page-table allocation/reclamation, general address-space lifecycle, kernel heap, multi-bank boot mapping and exception-fixup-safe user copies remain incomplete. GICv3 is unsupported. SMP remains disabled.

## Zig userspace

Zig 0.13.0 is pinned in hosted workflows. Rust 1.88.0 is pinned in `rust-toolchain.toml`. Zig modules provide:
- User ABI and runtime.
- Service lifecycle/dependency manager foundation.
- Storage block contract, borrowed RAM disk, NebulaFS v1 and fixed-capacity VFS descriptor layer; these are foundations and not yet a mounted root filesystem.
- Hardware registry and service lifecycle abstractions.
- Graphics surfaces/windows/display backend contract and input event queue.
- Network protocol and interface/service foundations.
- Application package, permission, lifecycle and registry foundations.
- Boot dependency planning.

**Important:** Most Zig subsystem modules are host-tested abstractions. They are not all wired to live kernel drivers or running as independent service processes.

## Hardware status on QEMU virt

| Hardware | Current status |
|---|---|
| PL011 serial | Operational |
| GICv2 and generic timer | Operational |
| VirtIO block | Sector-0 reads and sector-1 write/read-back verified on AArch64 and ARMv7-A QEMU. No mounted filesystem. |
| VirtIO network | Transport discovery only; no packet I/O driver |
| VirtIO GPU | Transport discovery only; no display presentation |
| VirtIO keyboard/mouse | Transport discovery only; no userspace input delivery |

No physical-device support is claimed.

## Hosted build and verification

GitHub Actions builds the Rust kernel and Zig init for AArch64 and ARMv7-A, runs Rust/Zig host tests, checks formatting and ABI constants, and boots QEMU. The current K2–K8 branch extends host tests for frame leases, page-table operations, user permissions, interrupt registration, timekeeping and scheduler wakeup. Latest K6 driver-framework head `ca000f43ace8e6f7a95b5024bad95de246d80f55` passed Host checks `51560397642`, Quality `51560397641`, ARM build/QEMU `51560397656`, and Zig userspace U1 `51560397638`. Later changes still require their own completed workflow runs.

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

`build.zig` retains a historical Zig freestanding bring-up target for experiments and legacy host tests. It is **not** the production kernel, is not part of the Rust boot path, and must not be treated as a bootable Nebula kernel. The production kernel remains Rust.

## Release engineering

R1–R5 work is tracked on `release/r1-r5-integrated-system`. U-series and R-series work is preserved separately and is not modified by the kernel implementation branch.

Nebula Mobile is **not release ready**. Persistent service launch/recovery, a mounted root filesystem, operational network/display/input paths, complete process capabilities, stress/security campaigns, performance baselines and physical-device qualification remain open release gates.
