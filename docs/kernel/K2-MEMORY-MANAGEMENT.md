# K2 — Memory Management and Address-Space Integration

**Branch:** \`kernel/k2-granular-ram-mappings\`  
**Base:** \`457019581ebc1be4b53d7ac7fa7cca429e674f85\` (merged PR #22)  
**Implementation commit validated: \`457dead6e6ca89b87792e84b4a901e19e468f850\`  
**Status:** In progress; K2 is not complete.

## Reused baseline

This continuation preserves the merged K1/K2 implementation and the existing heap, frame allocator, owner-bound frame leases, ELF loader, per-slot process model, architecture descriptor helpers, and syscall ABI v1. It does not introduce a second allocator or change the Zig userspace ABI.

## Multi-bank boot memory and granular direct mapping

- Boot consumes every populated FDT \`memory_banks\` entry. The memory handoff rejects zero-sized, overflowing, duplicate, overlapping, or unsupported ranges and checks conflicts with the kernel image, DTB, reserved regions, and MMIO.
- The complete bank slice is passed to \`FramePool::new\`. Only complete pages inside usable banks enter the free pool. Physical holes and reserved pages remain unavailable, and allocation runs cannot bridge unmanaged gaps.
- The supported identity-map aperture is 2 GiB above \`RAM_BASE\`. AArch64 uses a second L2 table for the high 1 GiB; ARMv7-A uses its L1 section map across the aperture. The user ELF virtual window remains excluded from the identity map and reserved from physical allocation.
- Fully covered, unreserved regions retain efficient large mappings: 2 MiB blocks on AArch64 and 1 MiB sections on ARMv7-A. The first boot granule retains 4 KiB leaf mappings so individual kernel, read-only, user-data, and reserved pages can have distinct permissions or remain unmapped.
- Partially covered blocks and blocks containing reserved overlays are no longer quarantined wholesale. AArch64 now installs L3 page tables and ARMv7-A installs coarse second-level tables, mapping only 4 KiB pages fully contained in a usable bank and not intersecting a reservation.
- Granular page-table backing is allocated with \`FramePool::alloc_owned_in_range\`. The allocator is restricted to the already identity-mapped boot granule or a fully mapped, unreserved block; the kernel never writes a page table through an unmapped physical alias. Each table frame has a retained owner-bound lease for the lifetime of the direct map.
- Granular table capacity is bounded at 512 tables per architecture. If the capacity is exceeded or no already-mapped backing page is available, boot fails explicitly rather than returning an inaccessible frame. These permanent direct-map tables are not reclaimed during normal operation.
- After publishing descriptors and invalidating stale translations, the architecture code allocates a probe page from the first granular region, writes and reads it through its identity address, clears it, and releases its lease. This makes a missing or malformed granular mapping a boot failure rather than a silent bookkeeping success.
- The QEMU matrix now includes a 65 MiB AArch64 configuration (partial 2 MiB block) and a 65 MiB + 4 KiB ARMv7-A configuration (partial 1 MiB section), in addition to the existing 64 MiB, 256 MiB, 1 GiB, and 2 GiB cases.
- The 2 GiB configuration continues to probe the first address beyond the supported aperture and requires it to remain unmapped.

The existing \`FramePool\` overlap validation remains a second line of defense. Adjacent bank ranges are supported; overlapping bank ranges are rejected before MMU setup.

## Managed process roots and address-space lifecycle

The architecture backends are now connected to the live process path; the earlier documentation that described them as inactive is obsolete.

- \`create_user_address_space_locked\` creates a real \`AddressSpace\` using the architecture-specific backend and managed frame allocator. It seeds the new root with the established kernel mappings before publishing the process address-space pointer.
- AArch64 \`activate()\` selects the managed root returned by \`address_space_root(slot)\`, falling back to the static per-slot root only when no managed process root exists. ARMv7-A \`ttbr(slot)\` follows the same managed-root-first rule.
- ELF pages are mapped, protected, translated, and unmapped through the reusable \`AddressSpace\` object and architecture-specific descriptor backend. The address-space object owns its root, dynamically allocated intermediate tables, and the frame leases attached to its leaf mappings.
- User-copy validation and the architecture copy-fixup matrix operate with the managed process root active. The QEMU self-test exercises cross-page copies and first-, middle-, and final-byte fault positions.
- Process teardown destroys the managed address space and releases its mapping and table leases. If the process is still executing on its own root, teardown is deferred until the scheduler has switched to another address space.
- Shared user mappings clone a genuine source frame lease for the target process. The dual-address-space backend test maps, unmaps, remaps, changes protection, destroys the source first, verifies the target mapping still translates, and then verifies that final target teardown restores the frame count.
- Static per-slot roots remain as kernel mapping templates and as the fallback for slots without a managed process root. Kernel mappings are borrowed through the established static tables; the dynamic address space owns the process root and its dynamically created user mapping tables.

## Remaining address-space limits

The managed process path supports arbitrary validated page mappings within the configured user virtual range, but it remains intentionally bounded.

- The ELF loader itself retains its 1 MiB image window and 256-page image limit. This is an ELF-loader policy, not a restriction on the reusable mapping API.
- Kernel process-memory APIs support arbitrary page-aligned user addresses in \`[0x1000, 0xe0000000)\`, single-page and contiguous-range map/unmap/protect operations, and shared single-page or range mappings. Range mapping rolls back newly installed target pages on collision or allocation failure. The boot self-test exercises mappings outside the ELF image window, cross-process shared leases, protection changes, source-before-target unmapping, and private/shared range rollback.
- The version-1 \`SYS_MMAP\`/\`SYS_MUNMAP\` syscall contract remains a single compatibility mapping at the architecture's established user-data window. The generalized range APIs are currently kernel interfaces; a userspace ABI for arbitrary mmap ranges has not been added.
- Each user process receives a private one-page stack through its managed address space, with the adjacent guard page left unmapped. A growable stack policy and demand paging are not implemented.
- \`AddressSpace\` has a fixed capacity of 512 leaf mappings. Each architecture backend has a 512-record managed page-table registry; exhaustion is explicit and deterministic, and the boot self-test proves release restores the frame count. The global frame lease store is bounded at 4096 leases and has exhaustion/recovery coverage.
- The static per-slot roots remain kernel mapping templates and fallback roots for non-user slots; live user process mappings and stacks are installed in their managed roots.
- SMP remains disabled. Page-table and allocator mutation are serialized by the existing single-CPU kernel lock; no SMP-safety claim is made.

## Fault-contained user access

- Full-range validation and per-page user permission checks remain in front of syscall copy-in/copy-out.
- AArch64 and ARMv7-A use small assembly copy loops with explicit exception-fixup labels. A synchronous hardware fault is recoverable only when the saved fault PC is inside one of those copy loops.
- The fixup returns the number of bytes copied successfully. This defines short-copy behavior as a copied prefix: kernel callers treat any short copy as failure and must not consume partially filled kernel input buffers. A copy-to-user may have written a prefix before a later fault; the syscall reports failure rather than claiming the whole buffer was transferred.
- Faults outside the copy-loop address ranges continue through the ordinary kernel-fault path and are not converted into user-copy errors.
- The boot self-test probes unexpected read and write faults at the unmapped top of the supported RAM aperture.

This validates the tested QEMU architectures and the current fault-containment path. It does not establish physical-device qualification or SMP correctness.

## Reusable address-space engine

\`src/address_space.rs\` provides an allocation-free address-space engine with a backend contract for architecture descriptors, managed table-frame allocation, lease validation/cloning/release, and TLB invalidation. It supports configurable level geometry, page map/translate/protect/unmap, shared-frame lease cloning, transactional contiguous-range mapping, rollback of newly allocated intermediate tables, and bottom-up reclamation of empty tables.

The architecture backends are:

- \`src/address_space_a64.rs\`: AArch64 4 KiB translation-table frames, owner-bound table leases, stage-1 table/page descriptors, shared mapping lease operations, and per-VA EL1 TLB invalidation.
- \`src/address_space_a32.rs\`: ARMv7-A short descriptors. Its first-level root is allocated as four contiguous 4 KiB frames with 16 KiB physical alignment; coarse second-level tables use managed frame runs tracked by \`FrameRunLease\`.
- \`src/frame.rs\` and \`src/frame_pool.rs\`: aligned contiguous allocation, bounded allocation from a caller-designated already-mapped range, owned frame runs, and independent frame leases for shared ownership.

Host tests cover mapping, translation, permission changes, shared lease lifetime, duplicate and stale-owner rejection, table exhaustion rollback, table reclamation, discontiguous banks, reservations, and constrained page-table backing allocation.

## Kernel heap

The kernel heap arena is 256 KiB, backed by 64 managed frames after the frame pool is initialized. This avoids growing the ARMv7-A statically linked BSS. Allocation is single-CPU serialized; SMP remains disabled and the heap is not claimed to be SMP-safe. Existing heap tests cover alignment, splitting, coalescing, reuse, and exhaustion.

## Regression and QEMU validation

The implementation branch adds or retains coverage for:

- discontiguous RAM banks, holes, reserved overlays, overlapping-bank rejection, and end-address overflow;
- frame lease ownership, shared lease retention, stale tokens, wrong-owner release, exhaustion, and recovery;
- managed page-table allocation, translation, permission changes, unmap, intermediate-table reclamation, and final frame release;
- dual-address-space shared-frame lifetime, including source-before-target teardown;
- user-copy cross-page behavior and first/middle/final fault positions;
- fragmented-RAM mapping probes on both architecture page-table formats;
- repeated process/ELF load, execution, wait/reap, and teardown.

## Validation record

Implementation commit \`457dead6e6ca89b87792e84b4a901e19e468f850\` passed all four required workflows:

- Host checks: run **51371640836** — formatting, host tests, and Clippy passed.
- Quality: run **51371641178** — Zig/Rust formatting and host tests passed.
- Zig userspace U1: run **51371640977** — AArch64 and ARMv7-A userspace tests and freestanding builds passed.
- ARM build and QEMU: run **51371640969** — both architecture builds, deterministic system-image verification, both default QEMU boots, and the complete QEMU acceptance matrix passed.

All four workflows completed successfully on the same implementation commit.

The retained default-boot artifact logs show the AArch64 reserved-overlay case installing one granular table for 256 usable pages and passing the full 40-test self-test. The ARMv7-A default boot passes the same 40-test self-test; the additional ARMv7-A partial-section case is exercised by the acceptance matrix. The latest run artifact is available from workflow run **51371640969**.

## Remaining K2 completion gates

1. Add a deterministic failed-process-creation test that forces failure after the managed root and at least one user page have been allocated, then proves address-space tables, mapping leases, kernel stack frames, process identity, and handle state are all rolled back.
2. Add a repeated spawn/exit/wait/reap pressure test that runs alongside shared mappings and verifies the frame pool, table registries, process slots, and heap return to their baseline capacities.
3. Decide whether K2 includes a new userspace syscall ABI for arbitrary mapping ranges. The kernel mapping APIs are generalized and tested, but ABI v1 deliberately retains its single fixed compatibility mapping; do not silently change the existing ABI.
4. Keep the explicit bounded-capacity behavior documented: 512 mappings per address space, 512 managed tables per architecture registry, 512 granular direct-map tables, and 4096 frame leases. These capacities must continue to fail safely and recover cleanly under pressure.
5. Re-run formatting, lint, all host tests, both architecture builds and boots, Zig userspace, and the complete QEMU acceptance matrix after the final implementation and documentation changes.

**K2 is not complete.** The current branch has generalized kernel mapping APIs, transactional range rollback, 512-entry managed-table registries, frame-lease and mapping-capacity tests, and granular fragmented-RAM mappings. The remaining process-failure and repeated-lifecycle pressure tests above are still required before K2 can be called complete.
