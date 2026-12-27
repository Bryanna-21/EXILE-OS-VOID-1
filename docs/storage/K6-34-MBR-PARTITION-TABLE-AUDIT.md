# K6.34 — Read-only MBR partition-table audit

## Scope

K6.34 adds `Fat32::audit_partition_table` and includes its report in the
explicit `audit_volume` result. It re-reads sector zero only when the mounted
volume starts at a nonzero device sector, which distinguishes an MBR-backed
partition from a superfloppy whose sector zero is the FAT32 volume boot record.

For MBR-backed volumes, the report includes:

- MBR signature validity.
- Number of non-empty primary partition entries.
- Invalid boot-indicator count (only `0x00` and `0x80` are accepted).
- Invalid extent count, including empty, zero-start, zero-length, type-zero,
  overflowed, and out-of-device extents.
- Number of overlapping valid primary partition pairs.
- Number of FAT32 entries whose start and length exactly match the mounted
  volume, plus the first matching slot and partition type.
- Whether exactly one matching FAT32 entry exists and the MBR signature is
  valid.

Superfloppy volumes are reported as not partitioned. The audit does not
interpret their boot sector as a partition table.

## Validation

Regression tests cover superfloppy classification, a valid FAT32 partition,
invalid boot indicators, overlapping extents, out-of-device extents, a
post-mount partition-size change, a changed MBR signature, and no-write
behavior.

## Boundaries

This is a diagnostic primary-table audit only. It does not parse extended
partition chains or logical partitions, validate partition boot code, repair
partition metadata, remount the volume, or change cached geometry. It is not
invoked during mount or normal file operations. Device read errors propagate.
