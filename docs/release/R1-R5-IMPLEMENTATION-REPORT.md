> **Historical R1–R5 snapshot:** This report describes the early release branch before K6–K8 integration. Its “still missing” lists are historical and are superseded by README.md, K8-INTEGRATION-AND-QUALIFICATION.md and RELEASE-READINESS.md.

# R1–R5 Implementation Report

**Status: IN PROGRESS — NOT RELEASE READY.** This report distinguishes executable kernel paths from Zig subsystem models and QEMU transport discovery.

## Architecture and baseline

- Rust `no_std` is the authoritative kernel for AArch64 and ARMv7-A.
- Zig 0.13.0 builds freestanding userspace ELFs and supplies runtime/service/application code.
- Assembly is limited to architecture entry, exception, context and privilege-transition code.
- QEMU `virt` is the supported integration platform.

## R1 — Kernel

Implemented and exercised:
- ELF32/ELF64 static `ET_EXEC` validation, architecture checks, program-header bounds, segment overlap and page-overlap rejection, W^X enforcement and executable entry validation.
- Kernel-owned physical frames for each ELF `PT_LOAD` page, zero-filled BSS, page-table mappings with per-segment permissions, process-private mappings and image reclamation.
- AArch64 EL0 and ARMv7-A PL0 transitions; timer-preemptive scheduling; process identifiers; exit/wait/reap; bounded parent-child IPC; one private data-page MMAP/MUNMAP; validated user writes.
- Stable syscall ABI v1. Syscall 13 now provides a read-only, single-sector (512-byte) VirtIO block read. The kernel validates the entire writable user destination before copying from a kernel-owned bounce buffer.
- The embedded Zig init ELF is validated, loaded into private user pages and executed by the process scheduler.

Still missing:
- General multi-page dynamic mmap/unmap and address-space lifecycle APIs.
- General user-created thread API, process handles/capabilities, arbitrary executable package discovery and a fully featured process table.
- Block writes, asynchronous I/O, storage queue concurrency, and a mounted production filesystem.
- General spawn-from-user-supplied-ELF syscall and full process supervision.

## R2 — Hardware

Verified on QEMU virt:
- FDT discovery of RAM, CPUs, PSCI, GICv2, PL011 and VirtIO-MMIO transports.
- GICv2 interrupt delivery and generic timer.
- PL011 serial output.
- Legacy VirtIO-MMIO v1 block initialization and polling sector reads. The kernel reads the QEMU test marker at boot, and Zig init reads sector 0 again through syscall 13.

Detected but not operational:
- VirtIO network, GPU and input transports are identified only. Packet I/O, framebuffer presentation and input-event delivery are not implemented.
- No physical-device support is claimed.

## R3 — Boot to userspace

Verified chain:
1. QEMU enters the architecture assembly boot path.
2. Rust initializes UART, FDT, MMU, frame allocator, GICv2 and timer.
3. The build compiles Zig init for the selected architecture and embeds its ELF in the Rust kernel.
4. The kernel validates ELF metadata, allocates/maps private PT_LOAD pages and starts the init process in EL0/PL0.
5. Zig init executes the ABI, prints its entry marker, reads the QEMU block test sector using the kernel syscall and exits.
6. The kernel supervisor waits for the init process and checks its result.

Not yet present: persistent init, actual service-process launch/recovery, filesystem mounting, display/input startup and system UI.

## R4 — Images

- Raw AArch64 `Image` and ARMv7-A `zImage` boot payloads are built with their matching Zig init ELF.
- NBI v1 packages kernel ELF, raw kernel payload, init ELF and a deterministic USTAR bootstrap seed with SHA-256 digests and range validation.
- NBI is a release bundle, not a directly bootable disk and not a mounted root filesystem. Kernel boot does not currently parse NBI or mount the USTAR seed.

## R5 — Hardening and measurements

Implemented controls include W^X page permissions, user/kernel privilege separation, bounded pointer validation, isolated process image pages, IPC relationship checks, ELF validation, process fault containment and a kernel-mediated block-read buffer check.

Not completed: complete capability permissions, service isolation, syscall fuzzing, broad interrupt/device stress, full filesystem recovery, independent security review and reproducible performance benchmarks. No performance numbers are claimed.

## Evidence policy

The ARM/QEMU workflow must pass on the current branch head and its serial log must contain both `NEBULA-INIT: Zig userspace entered` and `NEBULA-INIT: validated block read`. Host tests and compilation alone do not prove boot or device operation. The release-readiness document lists the remaining gates.
