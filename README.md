# Nebula Mobile

Nebula Mobile is an experimental operating-system implementation. **The authoritative bare-metal kernel is Rust**; Zig implements freestanding userspace and the service, storage, networking, graphics, input and application foundations. Assembly is limited to architecture entry, exception, context and privilege-transition code.

**Targets:** AArch64 primary; ARMv7-A compatibility. **Integration platform:** QEMU `virt`.

## Implemented kernel and boot path

- Rust `no_std` kernel boot for AArch64 and ARMv7-A.
- FDT discovery for RAM, CPUs, PSCI, GICv2, PL011 and VirtIO-MMIO topology.
- MMU, physical frame allocator, user/kernel permissions and W^X enforcement.
- GICv2 interrupt delivery, generic timer and PL011 serial.
- Fixed-capacity priority scheduler, EL0/PL0 transitions, process IDs, parent-child spawn/wait/reap, bounded IPC, and one private data-page MMAP/MUNMAP.
- ELF32/ELF64 static executable validation and page-backed PT_LOAD loading. The loader allocates process-private frames, copies file data, zeroes BSS, applies segment permissions and reclaims pages at process exit.
- Syscall ABI v1, including validated UART writes and a read-only 512-byte VirtIO block-sector syscall.
- The kernel embeds and executes a separately built Zig init ELF in user mode. Init writes a serial marker, reads the QEMU block test sector through the new syscall, validates its contents and exits.

## Zig userspace

Zig 0.13.0 is pinned in hosted workflows. Rust 1.88.0 is pinned in `rust-toolchain.toml`. Zig modules provide:
- User ABI and runtime.
- Service lifecycle/dependency manager foundation.
- Storage block contract, VFS mount registry and configuration store.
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
| VirtIO block | Device initialization and sector reads operational; no mounted filesystem or block writes |
| VirtIO network | Transport discovery only; no packet I/O driver |
| VirtIO GPU | Transport discovery only; no display presentation |
| VirtIO keyboard/mouse | Transport discovery only; no userspace input delivery |

No physical-device support is claimed.

## Hosted build and verification

GitHub Actions builds the Rust kernel and Zig init for AArch64 and ARMv7-A, runs Rust/Zig host tests, checks formatting and ABI constants, and boots QEMU. The ARM/QEMU workflow builds and verifies deterministic NBI v1 bundles and checks that Zig init performs the QEMU block read.

The user does not need to install development tools locally to review hosted CI evidence.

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

R1–R5 work is tracked on `release/r1-r5-integrated-system`. See:
- `docs/release/R1-R5-IMPLEMENTATION-REPORT.md`
- `docs/release/BOOT-TO-USERSPACE.md`
- `docs/release/SYSTEM-IMAGE-FORMAT.md`
- `docs/release/SECURITY-HARDENING.md`
- `docs/release/PERFORMANCE-REPORT.md`
- `docs/release/RELEASE-READINESS.md`

Nebula Mobile is **not release ready**. Persistent service launch/recovery, a mounted root filesystem, operational network/display/input paths, complete process capabilities, stress/security campaigns and performance baselines remain open release gates.
