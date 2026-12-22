# K2 — Memory Management

**Branch:** `kernel/k2-memory-management-completion`  
**Base:** `16b91784d0c4b12752161edeb9e9d618c36f8d82`

## Existing K2 foundation inherited from main

The current main baseline already contains managed frame pools with discontiguous-range support, generational owner-bound frame leases, AArch64/ARMv7 leaf mapping helpers, and page-by-page user-buffer permission validation. These facilities are reused; this branch does not introduce parallel replacements.

## New implementation in this branch

- `FramePool::new` now validates the complete usable-bank list before mutating allocator metadata. Zero-length and overflowing banks are rejected, and overlapping or duplicate bank ranges return `PoolError::OverlappingRegion` rather than being silently coalesced.
- Added host regressions for overlapping-bank rejection, adjacent-bank acceptance and deterministic allocator exhaustion. Existing discontiguous-bank/gap tests remain in place.

## Existing K2 foundation

- The managed frame pool retains usable-page membership and boot reservation tracking, and now adds generational frame leases. A frame can have multiple owner-bound leases; it is returned to the allocator only after the last lease is released.
- Direct frees and reservation changes reject frames with live leases. Stale lease tokens and cross-owner release attempts are rejected.
- Lease metadata is held in a dedicated static `FrameLeaseStore`, not embedded in the boot-local allocator object. The table supports 2,048 leases, enough for the fixed user-slot/page limit. Process ELF image pages are allocated with the process PID as owner and reclaimed through their recorded lease. The legacy allocator remains available for kernel stacks and existing boot users.
- AArch64 and ARMv7 leaf-table helpers now implement checked 4 KiB map, walk, permission update and unmap operations. The architecture mapping paths use those helpers and perform per-VA TLB invalidation.
- User-buffer validation now checks the complete permitted range and walks every covered page for user access permissions before copy-in or copy-out. This includes cross-page buffers and write-permission checks.

## Still incomplete

- Boot explicitly rejects `memory_count != 1` and currently accepts only one contiguous FDT RAM bank. The pool's discontiguous-range host coverage does not establish multi-bank runtime support.
- Per-process page-table storage is still statically preallocated in fixed architecture tables. Dynamic page-table frame allocation, table reclamation, general-purpose address-space creation/destruction, and general map ranges are not implemented.
- There is no kernel heap or general allocation API. The early boot stack was expanded to 288 KiB after QEMU exposed stack exhaustion during the enlarged allocator initialization.
- User copies validate mappings and permissions before touching user virtual addresses, but there is no architecture exception-table/fixup mechanism to recover from an unexpected hardware fault during the copy.
- Shared frame leases are implemented as an ownership primitive; a general cross-process shared-memory mapping API is not yet connected.
- Address-space separation remains constrained to the existing per-slot layout and ELF window.

## Validation

Host tests cover frame ownership, shared lease lifetime, stale/cross-owner release, reservation conflicts, AArch64 and ARMv7 leaf mapping operations, permission checks, and existing allocator boundary behavior. Host checks run `51146523440` and Quality run `51146523465` passed on commit `9837a21aefca475c1f9e25581c1375c2de6dedd8`. Both AArch64 and ARMv7-A QEMU boot tests passed in run `51146523442`. QEMU boot is not physical-device qualification.

**Status:** Partially implemented. K2 is not complete until dynamic table allocation/reclamation, full address-space lifecycle, heap support, fault-contained user access, multi-bank boot mapping and stress/pressure tests are implemented and validated.


## Completion status

**K2 remains incomplete.** This branch currently contains a focused allocator-validation improvement only. Boot still rejects multiple FDT banks and passes only the first bank to the allocator. Architecture MMU setup still maps a single contiguous RAM bank; page-table trees remain statically allocated; no reusable address-space lifecycle or kernel heap has been added; and user copies have no hardware fault-fixup path. These are explicit remaining implementation requirements, not documentation-only exclusions.

Validation for the new commit is pending: `d49df6e4fbe923394d99d9b9cdaa309c9440a59d`. Do not treat queued workflows as passing.
