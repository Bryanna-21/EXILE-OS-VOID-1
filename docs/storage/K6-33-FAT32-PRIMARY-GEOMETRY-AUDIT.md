# K6.33 — Primary FAT32 BPB geometry audit

## Scope

K6.33 adds field-by-field checks to the explicit, read-only boot-sector audit.
The current primary BPB is compared with the geometry captured when the
filesystem was mounted.

## Reported checks

- Bytes per sector and sectors per cluster.
- Reserved-sector count and FAT count.
- Total-sector count and FAT size.
- Root cluster.
- FSInfo and backup boot-sector pointers.
- Derived FAT/data-region offsets and data-cluster count.
- FAT32 legacy fields required to remain zero by this implementation.

## Behavior and limits

- The audit does not remount or change cached geometry.
- It does not alter allocation, lookup, or file operations.
- No media writes or repair are performed.
- This is a consistency snapshot, not a substitute for mount-time validation
  or a guarantee against concurrent media changes.
- Device read errors propagate.

## Regression coverage

Tests cover a matching BPB, post-mount changes to geometry fields, reserved
metadata pointer changes, and no-write behavior.
