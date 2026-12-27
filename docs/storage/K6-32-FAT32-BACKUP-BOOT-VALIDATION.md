# K6.32 — FAT32 backup boot-sector validation

## Scope

K6.32 extends `Fat32::audit_boot_sector` with independent checks for the
declared backup boot sector's jump-instruction shape and hidden-sector count.

## Checks

- Backup boot signature.
- Backup jump-instruction shape using the same accepted forms as the primary.
- Backup BPB hidden-sector count against the mounted volume's absolute start.
- Existing BPB/extended-BPB comparison against the primary sector.

The checks are reported independently. The BPB comparison remains useful as
an aggregate consistency check and does not include boot-code bytes.

## Safety and limitations

- Read-only audit; no mount-time scan, repair, or allocation-policy changes.
- A backup sector outside the reserved region is never read; its fields remain
  unknown.
- The audit validates basic structural fields only. It does not execute or
  authenticate boot code and does not prove that either boot sector is safe
  or authoritative.
- Device read errors propagate.

## Regression coverage

Tests cover a matching backup, BPB mismatch, independently malformed backup
jump and hidden-sector count, out-of-range backup location, and no-write
behavior.
