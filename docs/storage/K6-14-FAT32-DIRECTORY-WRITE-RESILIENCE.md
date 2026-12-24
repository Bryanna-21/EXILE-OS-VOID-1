# K6.14 — FAT32 directory-entry write resilience

## Implemented

- Added an allocation-free bounded directory-record batch writer for up to three records (two VFAT LFN records plus the short entry).
- Read and stage every affected sector before writing any of them.
- Coalesce multiple directory records targeting the same sector into one sector write.
- On a reported sector-write error, attempt restoration of the failed sector and all previously written sectors in reverse order.
- Route single directory-entry writes through the same rollback path.
- Publish a VFAT long-name sequence as one bounded batch instead of writing LFN records and the short entry separately.
- Retire the previous LFN sequence and short entry together during rename cleanup.
- Add host fault-injection coverage for rollback across two sectors and coalescing records within one sector.

## Failure semantics and limits

The rollback is best-effort. A device can fail while restoring sectors, and power loss can interrupt a multi-sector batch. This is not a journal, transaction log, durable-ordering guarantee, or crash-atomic filesystem update. If rollback itself fails, directory metadata may remain inconsistent. The existing block-device flush limitation is unchanged.

The batch bound is three records, matching the current two-record VFAT name limit plus one short entry. The normal boot and mount path is unchanged. No physical-media qualification is claimed.

## Validation required

The exact PR head must pass host tests, rustfmt, Clippy, Zig userspace, toolchain checks, and both ARM QEMU workflows before merge.
