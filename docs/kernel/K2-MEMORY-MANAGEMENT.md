# K2 — Memory Management

## Current implementation slice

K2 is being implemented incrementally on `kernel/k2-k8-complete-kernel-foundation`.
The first implementation slice adds a managed physical frame pool in `src/frame_pool.rs`
and connects it to the kernel's boot-time allocator in `src/kernel.rs`.

The managed pool has three distinct bitmaps:

- allocation state, owned by the existing frame bitmap allocator;
- managed-page membership, populated only from supplied usable-RAM ranges;
- boot reservation state, which prevents a later free from releasing a reserved page.

The pool supports discontiguous usable ranges inside its address span. Pages outside those
ranges remain unavailable. Range arithmetic is checked, only complete pages are admitted,
overlapping usable ranges do not double-count pages, and free operations reject unmanaged,
reserved, unaligned, out-of-range and already-free pages. The legacy `FrameAlloc` API remains
available for existing callers and tests.

## Integration boundary and limitations

The current boot path still requires one contiguous RAM bank because both architecture MMU
backends currently install a single identity-mapped RAM window. The managed pool's
discontiguous-bank support is unit-tested, but it is not yet used to claim multi-bank bare-metal
boot support. K2 must first extend the AArch64 and ARMv7-A mapping backends to represent the
actual physical layout safely.

This slice does not yet provide reference-counted shared frames, dynamic page-table allocation,
page-table walking, general map/unmap/protect operations, per-process page-table ownership,
fault-safe user copy, or a kernel heap. The existing static address-space templates and bounded
user-range predicate are not substitutes for those features.

## Validation

The new host tests cover:

- two discontiguous usable banks with a non-allocatable gap;
- boot reservations and idempotent reservation;
- rejection of frees outside managed RAM;
- inward page alignment of partial bank edges;
- malformed/overflowing ranges and undersized metadata.

The K2 slice is not complete until the hosted CI results for this branch are green and the
remaining dynamic VM, reclamation, heap, and user-access gates have implementation and
integration evidence. QEMU success on this slice does not establish physical-device support.
