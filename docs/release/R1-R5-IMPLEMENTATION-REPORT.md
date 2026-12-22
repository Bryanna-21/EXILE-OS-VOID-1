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
- Version query syscall and process identifiers.
- Parent-owned spawn/wait syscalls for entries already linked into the kernel's user-text section.
- Bounded parent/child IPC queues and send/receive syscalls.

**Not implemented yet:** loading ELF segments into new address spaces, dynamic page mapping, arbitrary independent executable images, general thread API, handle tables, general wait/reparent semantics, capability enforcement, and a complete versioned syscall surface.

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
