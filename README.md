# Nebula Mobile

Nebula Mobile is an experimental operating-system kernel and Zig userspace foundation. The authoritative bare-metal kernel is Rust; Zig is used for userspace, services, networking libraries, graphics abstractions and applications. Assembly is limited to architecture entry/trap and context-switch code.

**Current platform:** QEMU `virt`, AArch64 primary and ARMv7-A compatibility.

## Current kernel capabilities

- Rust `no_std` kernel boot for AArch64 and ARMv7-A.
- Flattened device-tree parsing for RAM, CPU, PSCI, GIC, PL011 and VirtIO-MMIO topology.
- MMU enablement, physical frame allocator, kernel/user permission separation and W^X checks.
- GICv2 interrupt controller, generic timer and PL011 serial on the QEMU `virt` baseline.
- Fixed-capacity priority scheduler, EL0/PL0 transitions, per-task user stacks and fault containment.
- Bounded syscalls for scheduling, sleep, exit, ticks and UART output.
- On the R1–R5 development branch: ELF executable validation plus a tested PT_LOAD copy/BSS helper, parent/child process spawn/wait, bounded parent/child IPC, and a private one-page per-process mmap/munmap facility. The copy helper is **not yet wired to page-backed process mappings**; SPAWN only accepts code already linked into the kernel's user-text section.

## Zig userspace foundation

The repository contains Zig modules for:
- U1 runtime and syscall bindings.
- U2 service manager.
- U3 storage/VFS abstractions.
- U4–U6 hardware service, graphics/window and input abstractions.
- U7 network protocol and service foundations.
- U8 application metadata/package/lifecycle foundations.
- U9 system application service foundations.
- U10 boot dependency planning.

These modules are not yet a complete booted userspace. The Rust kernel does not yet load the separate Zig init ELF.

## Build and QEMU validation

The hosted GitHub Actions workflows build the Rust kernel for both supported architectures, run host tests and boot QEMU acceptance checks. The local scripts are provided for developers who already have the toolchains; no local installation is required to review hosted CI evidence.

```sh
./build.sh all
./run.sh aarch64
./run.sh armv7
./matrix.sh
cargo test --locked --lib --tests
```

The Rust kernel uses `linker-a64.ld` and `linker-a32.ld`; the produced raw kernel images are `dist/aarch64/Image` and `dist/armv7/zImage`.

## Current limitations

- QEMU `virt` is the supported integration platform; no phone port is claimed.
- GICv2 is supported; GICv3 is rejected.
- Storage, display, touchscreen, keyboard, USB, modem, Wi-Fi, audio and battery drivers are not yet operational.
- There is no production filesystem mount path, general dynamic virtual-memory mapping, ELF segment loader, independent Zig init execution, full process handle/capability system, or integrated root filesystem/system image.
- The current boot supervisor runs kernel and static user-mode self-tests and then powers off.
- No performance measurements or independent security review are claimed.

## Experimental Zig kernel bring-up

`build.zig` retains a small historical Zig freestanding bring-up target for experiments and host tests. It is **not** the production kernel and is not booted by the Rust boot path. The `Legacy Zig bring-up (non-production)` workflow only compiles that experimental target. Do not treat its ELF artifact as a bootable Nebula kernel.

## Release engineering

R1–R5 work is tracked on `release/r1-r5-integrated-system`. See:
- `docs/release/R1-R5-IMPLEMENTATION-REPORT.md`
- `docs/release/BOOT-TO-USERSPACE.md`
- `docs/release/SYSTEM-IMAGE-FORMAT.md`
- `docs/release/SECURITY-HARDENING.md`
- `docs/release/PERFORMANCE-REPORT.md`
- `docs/release/RELEASE-READINESS.md`

Nebula Mobile is **not release ready** until the documented boot-to-userspace, filesystem, device and system-image gates pass on the current commit.
