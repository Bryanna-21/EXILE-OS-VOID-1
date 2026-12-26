# K6.31 — FAT32 backup FSInfo audit

## Scope

K6.31 extends `Fat32::audit_fsinfo` to inspect the optional backup FSInfo
sector associated with the BPB backup boot-sector location. The candidate
sector is computed as the backup boot-sector index plus the primary FSInfo
sector index.

## Checks

- Candidate backup FSInfo sector is inside the reserved-sector region.
- Backup FSInfo lead, structure, and trail signatures are valid.
- Backup free-cluster hint matches the primary FSInfo copy.
- Backup next-free hint matches the primary FSInfo copy.

If the backup is outside the reserved region, it is not read. If signatures
are invalid, the hint comparisons are unknown. Device read failures propagate.

## Safety and limitations

- Read-only audit; no automatic repair or mount-time scan.
- Primary FAT remains authoritative for free-cluster state.
- Backup hints do not influence allocation or mount behavior.
- This compares the two hint fields and signatures; it does not establish
  crash consistency or prove that either FSInfo copy is correct.

## Regression coverage

Tests cover a matching backup copy, mismatched hint fields, invalid signatures,
an out-of-reserved-area location, and no-write behavior.
