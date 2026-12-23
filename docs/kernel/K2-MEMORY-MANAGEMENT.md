# K2 — Memory Management and Address-Space Integration

**Branch:** `kernel/k2-managed-page-table-backends`  
**Base:** `a07edddd08f2b4e27c05f5726bd2f49d2e7d0d5f`  
**Status:** In progress; K2 is not complete.

## Reused baseline

This branch preserves the merged K1/K2 implementation and PR #18 heap. It builds on the existing `FramePool`, owner-bound `FrameLease`, ELF loader, per-slot process model, AArch64/ARMv7 descriptor helpers, and syscall ABI v1. It does not add a second frame allocator or alter the Zig userspace ABI.

## Multi-bank boot memory

- Boot now consumes every populated FDT `memory_banks` entry instead of rejecting `memory_count != 1`.
- The boot memory handoff checks each bank and reservation for zero size, arithmetic overflow, duplicate/overlapping ranges, and conflicts with the kernel image, DTB, or MMIO ranges.
- The full bank slice is passed to `FramePool::new`. The pool uses one allocation bitmap plus compact bank and reserved-range metadata; only complete pages inside usable banks are freed into the allocator. Physical holes remain marked unavailable, and allocator runs cannot bridge an unmanaged gap.
- The supported direct-map aperture is 2 GiB above `RAM_BASE`. AArch64 uses a second L2 table for the high 1 GiB; ARMv7-A uses its existing L1 section map across the expanded range.
- AArch64 and ARMv7-A MMU setup receive the bank and reserved-region lists. Complete RAM blocks are mapped as Normal memory only when covered by a usable bank and not overlapped by a reservation. The boot granule uses leaf mappings so individual reserved pages can remain unmapped.
- Because the current direct-map page-table layout uses 2 MiB AArch64 blocks and 1 MiB ARMv7-A sections outside the boot granule, any partially covered or reserved block is conservatively quarantined from frame allocation. This prevents returning a frame whose identity address is not mapped. It also means some otherwise usable edge pages are intentionally not allocated yet; a fully granular direct map is still needed before claiming every usable page is available.
- The 2 GiB QEMU configuration is included in the acceptance matrix. The fault-containment self-test probes `0xC0000000`, the first address beyond the expanded aperture, so it remains unmapped in the 2 GiB configuration.

The existing `FramePool` overlap validation remains a second line of defense. FDT bank duplicates and overlaps are also rejected by the boot memory handoff before MMU setup.

## Dynamic process page-table ownership

- The process-private ELF leaf table is now allocated from managed RAM instead of being embedded in every static architecture `Space`.
- The table frame is allocated with `FramePool::alloc_owned(process_id)`; its `FrameLease` is retained for the lifetime of that process address space.
- AArch64 links the frame as the user-window L3 table; ARMv7-A links it as the corresponding L2 table. Both paths initialize the frame before publishing the parent descriptor and invalidate stale translations after linking.
- ELF page mappings are installed only after the table exists. Failed ELF loads clear the table and release all recorded page leases.
- Teardown clears all leaf entries, unlinks the now-empty table from its parent, invalidates translations, and only then releases the table-frame lease. The architecture layer refuses to unlink a non-empty table.

**Remaining limitation:** upper-level kernel page-table structures and the fixed process roots remain statically allocated. The implementation currently provides a managed, reclaimable process ELF leaf table, not a fully dynamic arbitrary-depth page-table tree. General empty-intermediate-table reclamation and unrestricted virtual-address ranges remain outstanding.

## Address-space lifecycle and shared mappings

The existing per-slot process lifecycle and fixed 1 MiB ELF virtual window remain in place. ELF page frames and the new leaf-table frame use genuine owner-bound leases, and the current loader rolls back mappings and frame ownership on failure.

The kernel now has internal page-level `map_shared_user_page`, `unmap_user_page`, and `protect_user_page` operations within the existing fixed ELF window. Shared mapping clones the source frame's owner-bound lease for the target process, records the target mapping, and rolls back the cloned lease if table installation or mapping fails. Teardown releases each mapping lease independently, so a shared physical frame is returned only after its final owner releases it.

A reusable general-purpose address-space object is still not complete. General create/destroy APIs, arbitrary validated map/unmap ranges beyond the fixed ELF window, permission transitions across arbitrary ranges, and process/ELF lifecycle integration through a single address-space abstraction remain required. Existing process identifiers, ELF loading rules, syscall ABI v1, and userspace compatibility are preserved.

## Fault-contained user access

- Full-range validation and per-page user permission checks remain in front of normal syscall copy-in/copy-out.
- AArch64 and ARMv7-A now use small assembly copy loops with explicit exception fixup labels. A synchronous hardware fault is recoverable only when the saved fault PC is inside one of those copy loops.
- The fixup returns the number of bytes copied successfully. This defines short-copy behavior as a copied prefix: kernel callers treat any short copy as failure and must not consume partially filled kernel input buffers. A copy-to-user may have written a prefix before a later fault; the syscall reports failure rather than claiming the whole buffer was transferred.
- Faults outside the copy-loop address ranges continue through the ordinary kernel-fault path and are not converted into user-copy errors.
- The boot self-test now probes unexpected read and write faults at the unmapped top of the supported RAM aperture.

QEMU validation is required before treating the architecture fixups as accepted. The self-test does not establish physical-device qualification.


## Reusable address-space engine — implementation status

The continuation branch adds `src/address_space.rs`, an allocation-free address-space engine with a backend contract for architecture table descriptors, managed table-frame allocation, frame-lease validation/cloning/release, and TLB invalidation. It supports configurable level geometry (three levels for AArch64 and two levels for ARMv7-A), page map/translate/protect/unmap, shared-frame lease cloning, transactional contiguous-range mapping, rollback of newly allocated intermediate tables, and bottom-up reclamation of empty tables.

Host tests exercise mapping, translation, permission changes, shared lease lifetime, duplicate/stale-owner rejection, table exhaustion rollback, and table reclamation.

The current continuation adds two architecture-specific managed-frame backends:

- `src/address_space_a64.rs` allocates and zeroes AArch64 4-KiB translation-table frames from `FramePool`, records owner-bound table leases, encodes stage-1 table/page descriptors, validates leaf leases, clones/releases shared mapping leases, refuses to release non-empty tables, and performs the required per-VA EL1 TLB invalidation sequence.
- `src/address_space_a32.rs` implements ARMv7-A short descriptors. Its first-level root is allocated as four contiguous 4-KiB frames with a physical 16-KiB alignment guarantee; each coarse second-level table uses a managed frame run. Root/table ownership and release are tracked through `FrameRunLease`.
- `src/frame.rs` now supports aligned contiguous allocation. `src/frame_pool.rs` provides up-to-four-page owned runs with one lease per page, validates all ownership tokens before release, and tests shared-frame retention while a run is released.
- Each architecture backend keeps its table-lease registry in a persistent state object so short-lived backend borrows can operate on address spaces across calls. The current registry is deliberately capped at 64 live table records to preserve the ARMv7-A 1-MiB boot-image linker constraint. This is enough for the current bounded process image workload, but it is a documented capacity limit for highly fragmented general address spaces.

**Important integration boundary:** the backends are implemented but are not yet activated by the live architecture switch path. AArch64 `activate()` and ARMv7-A `activate()` still switch to the legacy static per-slot roots; process and ELF operations still use the fixed ELF-window routines and separate mapping lease arrays. The backend modules deliberately document that TTBR activation and migration are still pending. Do not treat this as completed K2 hardware integration.

## Architecture backend self-test

After the managed frame pool and kernel heap are initialized, the boot path now runs the real architecture backend against a temporary, non-activated address space. Both target builds exercise root allocation, intermediate-table allocation, a user-page mapping, translation with a non-zero page offset, permission change, unmap, bottom-up intermediate-table reclamation, root destruction, and a before/after free-frame count check. Any error or frame leak is fatal to boot.

The QEMU run on commit `c3104a04a436caa8fc00f87ed43ca2715a9e493b` logged:

- AArch64: `managed page tables: allocation, walk, protect, unmap and reclamation PASS`; full Nebula self-test PASS.
- ARMv7-A: the same managed-page-table PASS marker; full Nebula self-test PASS.

The backend table-lease registry is now stored in a persistent architecture state object rather than being embedded in a temporary backend value. The current 64-record cap is shared across all live address spaces on that architecture and must be increased or made dynamically managed before claiming unrestricted fragmented address-space capacity.

This validates the backend's real managed-frame operations on both QEMU architectures. It does **not** validate switching a running process onto the new root: the self-test intentionally never activates it. The production process/ELF path still uses the legacy static per-slot roots and ELF-window helpers.

## Kernel heap

PR #18's bounded kernel heap remains in use. Its 64 KiB arena is allocated from 16 managed frames after the frame pool is initialized, avoiding growth of the ARMv7 boot image's statically linked BSS. Allocation is single-CPU serialized; SMP remains disabled and the heap is not claimed to be SMP-safe. Existing heap tests cover alignment, splitting, coalescing, reuse, and exhaustion. General allocation interfaces must continue to document ownership and failure behavior.

## Regression coverage

- New `boot.rs` host tests cover discontiguous RAM banks, holes, reserved overlays, duplicate/overlapping bank rejection, and end-address overflow.
- Existing `FramePool` tests cover bank gaps, reservations, ownership leases, shared lease lifetime, stale tokens, wrong-owner release, exhaustion, and recovery.
- Existing heap and leaf-descriptor tests remain enabled.
- Architecture self-tests now exercise recoverable unexpected user-copy read/write faults. The QEMU boot workflow must pass on both AArch64 and ARMv7-A before these paths are accepted.
- Repeated process/ELF load and teardown behavior must continue to pass the repository's boot self-tests and CI acceptance matrix.

## Validation record

- Base commit `f0fefcbf1b4b9c551e9b70cb1fb46ee87acc3c37`: Host checks and Quality passed; ARM/QEMU run on that baseline was cancelled when the implementation branch was created.
- Implementation commit `acbb4749a472dcbfc8ca2230a1345b6b3d00f920`: Host checks run **51172682253** passed. Quality run **51172682245**, ARM build/QEMU run **51172682209**, and Zig userspace run **51172682216** did not complete before subsequent commits superseded that SHA.
- Code commit `8f623ce5f969acbb21352c7b0c813f1d91acbfeb`: Host checks run **51177084649** passed; Quality run **51177084665** passed; ARM build and QEMU run **51177067152** passed, including both architecture boots and the full QEMU acceptance matrix; Zig userspace U1 run **51177066899** passed on AArch64 and ARMv7-A.
- Validation references are commit-specific. A later code or documentation commit must have its own complete workflow results before it can be called green.

- Validation for backend/runtime self-test commit `c3104a04a436caa8fc00f87ed43ca2715a9e493b`: Host checks **51315242816**, Quality **51315243125**, Zig userspace U1 **51315242815**, and ARM build/QEMU **51315242752** all passed; both managed-page-table boot self-tests and all QEMU matrix cases passed.
- Latest validation after persistent backend-state and 64-record ARM32 image-size adjustments, commit `e8b6c9320974731e45b2de917472ec6e698f452b`: Host checks **51316705071**, Quality **51316705031**, Zig userspace U1 **51316705129**, and ARM build/QEMU **51316705011** all passed. Both AArch64 and ARMv7-A builds and boot self-tests passed; all 14 QEMU matrix configurations reported 38/38 passing.

## Remaining K2 completion gates

1. Wire the implemented AArch64 and ARMv7-A managed page-table backends into the live architecture address-space switch path. Copy or construct the required kernel mappings safely, install the dynamic root, and validate TTBR/TTBCR/TTBR0 or TTBR/TTBCR-compatible activation and context-switch semantics.
2. Migrate process creation, ELF mapping, user-copy validation, shared mappings, and process teardown from the fixed ELF-window routines and separate per-slot lease arrays to the reusable address-space object. Preserve kernel mappings while reclaiming only owned dynamic tables.
3. Replace conservative block quarantine with granular mappings so supported usable RAM pages can be mapped without exposing reserved or absent memory.
4. Add stronger architecture tests for page-table allocation exhaustion/recovery, map/unmap/remap cycles, address-space destruction, shared-frame lifetime, cross-page and partial-copy faults, and repeated process teardown.
5. Pass formatting, lint, all host tests, AArch64 build/QEMU, ARMv7-A build/QEMU, Zig userspace, and every repository CI workflow on the final branch commit.

**K2 is not complete.** The new address-space engine is a tested implementation slice, but it is not connected to the live architecture page tables or process lifecycle. The remaining gates must be implemented and validated before K2 can be called complete.
