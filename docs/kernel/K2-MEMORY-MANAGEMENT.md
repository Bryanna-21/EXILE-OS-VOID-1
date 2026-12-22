# K2 — Memory Management

**Branch:** `kernel/k2-k8-accelerated-completion`  
**Base:** `16b91784d0c4b12752161edeb9e9d618c36f8d82`

## Implemented in this branch

- The managed frame pool retains usable-page membership and boot reservation tracking, and now adds generational frame leases. A frame can have multiple owner-bound leases; it is returned to the allocator only after the last lease is released.
- Direct frees and reservation changes reject frames with live leases. Stale lease tokens and cross-owner release attempts are rejected.
- Process ELF image pages are allocated with the process PID as owner and reclaimed through their recorded lease. The legacy allocator remains available for kernel stacks and existing boot users.
- AArch64 and ARMv7 leaf-table helpers now implement checked 4 KiB map, walk, permission update and unmap operations. The architecture mapping paths use those helpers and perform per-VA TLB invalidation.
- User-buffer validation now checks the complete permitted range and walks every covered page for user access permissions before copy-in or copy-out. This includes cross-page buffers and write-permission checks.

## Still incomplete

- Boot currently supplies only the first contiguous FDT RAM range to the allocator. The pool's discontiguous-range host coverage does not establish multi-bank runtime support.
- Per-process page-table storage is still statically preallocated in fixed architecture tables. Dynamic page-table frame allocation, table reclamation, general-purpose address-space creation/destruction, and general map ranges are not implemented.
- There is no kernel heap or general allocation API.
- User copies validate mappings and permissions before touching user virtual addresses, but there is no architecture exception-table/fixup mechanism to recover from an unexpected hardware fault during the copy.
- Shared frame leases are implemented as an ownership primitive; a general cross-process shared-memory mapping API is not yet connected.
- Address-space separation remains constrained to the existing per-slot layout and ELF window.

## Validation

Host tests cover frame ownership, shared lease lifetime, stale/cross-owner release, reservation conflicts, AArch64 and ARMv7 leaf mapping operations, permission checks, and existing allocator boundary behavior. The branch's current hosted workflow run must pass before this slice is considered validated. QEMU boot is not physical-device qualification.

**Status:** Partially implemented. K2 is not complete until dynamic table allocation/reclamation, full address-space lifecycle, heap support, fault-contained user access, multi-bank boot mapping and stress/pressure tests are implemented and validated.
