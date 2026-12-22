# K1 — Boot and Architecture Foundations

Status: **implementation in progress; not release-complete**.

## Implemented in this branch
- The boot path validates the DTB pointer with checked arithmetic before constructing a raw slice. It requires 8-byte alignment, a bounded FDT size, containment in the currently supported RAM window, and no overlap with the linked kernel image.
- The validation logic is host-testable in `src/boot.rs`.
- The FDT reader now checks supported header versions, block bounds and overlap, reservation-map termination, token alignment, nesting depth, property-name string boundaries, and bounded RAM-bank/reservation capacities.
- Multiple RAM banks and reserved ranges are represented explicitly by the parser. The current architecture MMU and bitmap allocator still accept one contiguous RAM bank; boot rejects a multi-bank description instead of silently treating it as contiguous.
- Firmware reservation-map entries and `/reserved-memory` ranges are passed to the existing allocator's reserve operation.
- Fixed-size per-CPU state and explicit offline secondary CPU records exist as groundwork. K1 does not release secondary CPUs.

## Existing architecture behavior retained
- AArch64 entry accepts the Linux arm64 Image handoff, takes the DTB in x0, accepts EL2 or EL1 entry, and transitions EL2 to EL1 before entering Rust.
- ARMv7-A entry accepts the Linux ARM zImage handoff, takes the DTB in r2, accepts HYP or SVC, and transitions HYP to SVC before entering Rust.
- Existing linker layouts, vector tables, MMU setup and QEMU boot scripts remain in place.

## Current limitations
- The allocator and static identity maps remain single-bank and QEMU-virt oriented. Multiple RAM banks are detected but deliberately rejected by the boot path until K2 supplies multi-region allocation and mapping.
- FDT interrupt-parent/phandle routing is not yet a complete generic interrupt topology. GICv3 remains explicitly unsupported.
- CPU feature probing is limited to requirements already exercised by the current architecture setup and timer-frequency check; no phone-SoC feature matrix is claimed.
- Per-CPU records do not imply secondary-core startup or SMP safety.
- QEMU regressions do not establish physical-device compatibility.

## Evidence
The branch CI workflows are the required source of truth: Host checks, ARM build/QEMU boot, Quality, and Zig userspace regressions. A final K1 report must cite the exact final commit and completed run IDs, and distinguish compile/link from QEMU runtime success.
