# Memory Lifecycle

**Status: fixed-size per-slot address spaces and single-page dynamic mapping; general VM lifecycle outstanding.**

## Current implementation
- ELF PT_LOAD segments are validated before page-backed loading.
- User image pages are tracked in a bounded per-slot frame list and removed before frames are returned.
- AArch64 and ARMv7-A have per-slot user page-table structures and architecture-specific TLB invalidation.
- The existing dynamic user-data syscall maps one fixed page per process slot.
- User-copy helpers validate the accessible user ranges before kernel copies.

## R6 gaps
- No general user virtual-region allocator or multi-page mmap/munmap ABI exists.
- Page-table ownership is static per scheduler slot rather than a separately allocated address-space object.
- Permission-change operations and guarded stack/heap regions are not exposed as a general VM interface.
- Failure-injection coverage for partial multi-page mapping and teardown is still required.

The R6 process registry does not itself create address spaces and is not evidence of memory isolation. Address-space independence must be verified by changing the same virtual address in two simultaneously executing processes and proving that each observes only its own backing frame.
