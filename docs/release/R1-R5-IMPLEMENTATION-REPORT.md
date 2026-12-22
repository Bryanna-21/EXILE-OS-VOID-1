# R1–R5 Implementation Report

**Status: IN PROGRESS — NOT RELEASE READY**

This report records verified repository capabilities and explicitly separates implemented kernel functionality from missing release gates. It must be updated only from hosted CI and QEMU evidence.

## Baseline

- Rust is the authoritative bare-metal kernel.
- Zig provides userspace libraries and service/application foundations.
- AArch64 is the primary target; ARMv7-A is retained as a compatibility target.
- QEMU `virt` is the currently supported integration platform.
- U1–U10 are present on `main` following merged PR #10.

## R1 — Kernel capabilities

Implemented before this mission:
- EL0/PL0 transitions for statically linked user text.
- Fixed-capacity scheduler and per-slot user stacks.
- Kernel/user memory permission checks, W^X policy and fault termination.
- Validated bounded UART write syscall.

Added on this branch:
- Allocation-free ELF32/ELF64 ET_EXEC program-header validator with architecture, bounds, alignment, overlap, entry-point and W^X checks.
- Allocation-free PT_LOAD copy helper that copies file bytes and zeroes BSS into a caller-owned contiguous memory window.
- Version query syscall and process identifiers.
- Parent-owned spawn/wait syscalls for entries already linked into the kernel's user-text section.
- Bounded parent/child IPC queues and send/receive syscalls.

**Not implemented yet:** wiring the PT_LOAD copy helper to kernel-owned frames and page-table mappings, loading ELF segments into new address spaces, general multi-page/dynamic page mapping, arbitrary independent executable images, general thread API, handle tables, general wait/reparent semantics, capability enforcement, and a complete versioned syscall surface.

## R2 — Hardware

Current verified platform support is limited to the QEMU `virt` baseline: FDT memory/CPU/PSCI/GICv2 discovery, PL011 UART discovery, and nested `/soc` VirtIO-MMIO node discovery. The kernel performs read-only VirtIO-MMIO v2 identification for attached block/network transports; QEMU boot scripts attach both and require their transport IDs to be reported. GICv2 interrupt delivery and generic timer remain active. UART and RAM assumptions remain platform-specific. VirtIO block/network, display and input devices do not yet have operational drivers or userspace data/event paths.

## R3 — Boot to userspace

The Rust kernel enters its kernel supervisor and runs on-boot tests. Zig init can be built as a freestanding ELF, but is not yet loaded or executed by the kernel. There is no production init-to-service-to-filesystem-to-UI startup chain.

## R4 — Images

The existing scripts produce a raw AArch64 Image and ARMv7-A zImage from the Rust kernel ELF. These are kernel boot artifacts, not complete root-filesystem/system images. No rootfs, application bundle, display/input stack or integrated userspace image is claimed.

## R5 — Hardening

Existing MMU permission controls, W^X mappings, user pointer validation, bounded queues and fault containment provide a starting point. KASLR, ASIDs, guard pages, dynamic VM, complete process isolation, service privilege boundaries, stress campaigns and independent security review remain open.

## Verification policy

- Host tests and formatting checks do not prove hardware operation.
- QEMU kernel boot does not prove Zig init execution.
- No performance measurements are published until captured on a reproducible hosted run.
- The release-readiness checklist is authoritative for release gating.

## Latest verified revision

Revision: `88903b9807d39bc12767d7f7b1c510890b3f21dd`

All four hosted workflows passed on this exact commit:
- [Quality](https://github.com/Bryanna-21/EXILE-OS-VOID-1/actions/runs/51060275043): Zig/Rust formatting and host tests.
- [Host checks](https://github.com/Bryanna-21/EXILE-OS-VOID-1/actions/runs/51060275124): Rust host tests, Clippy and formatting.
- [Zig userspace U1](https://github.com/Bryanna-21/EXILE-OS-VOID-1/actions/runs/51056781244): AArch64 and ARMv7-A userspace/ABI checks passed on the preceding kernel-ABI-equivalent revision `4cb76a3c2b1d529cd852dbc3b71afedd0f609863`; the subsequent ELF copy-helper change did not alter the Zig ABI.
- [ARM build and QEMU boot](https://github.com/Bryanna-21/EXILE-OS-VOID-1/actions/runs/51060275170): both Rust kernel architecture builds, AArch64 and ARMv7-A boot/self-tests, and the existing QEMU acceptance matrix.

### QEMU evidence on both architectures

The hosted boot script ran QEMU `virt` with a blank VirtIO block backend, user-mode network backend, VirtIO GPU, keyboard and mouse. On both AArch64 and ARMv7-A, serial output confirmed:
- PL011 discovered at `0x09000000`.
- Eight VirtIO-MMIO windows discovered.
- Block transport identified as device ID 2 at `0x0a000000`.
- Network transport identified as device ID 1 at `0x0a000200`.
- GPU transport identified as device ID 16.
- Keyboard and mouse transports identified as input device ID 18.
- Parent process spawned a child, waited for its exit result and reaped it.
- Parent and child exchanged bounded IPC messages.
- Parent and child mapped the same user virtual page to distinct backing pages; the child could not observe the parent's data.
- After MUNMAP, the child deliberately accessed the unmapped page and was fault-contained; the parent observed the expected FAULTED outcome while continuing normally.
- `NEBULA-MOBILE SELFTEST: PASS`.

This proves device-tree discovery and transport identification, not block I/O, packet transmission, display rendering, input-event delivery, or functional drivers. The process test proves scheduling/lifecycle for statically linked user-text entry points, one-page private data isolation, and unmap fault containment, not ELF image loading or general multi-page address spaces.
