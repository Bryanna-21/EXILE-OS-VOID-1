# K6.30 — FAT32 boot-sector audit

## Scope

K6.30 adds `Fat32::audit_boot_sector`, an explicitly invoked, read-only check
of the primary FAT32 boot record and the optional backup boot sector declared
by the BPB.

## Checks

- Primary boot signature.
- Recognized FAT32 boot jump-instruction shape.
- BPB hidden-sector count against the mounted volume's absolute start sector.
- Backup-sector declaration within the reserved-sector region.
- Backup boot signature and BPB bytes (offsets 11–89) when the declared
  backup sector is in range.

The audit does not read an out-of-range backup sector. Boot-code bytes are not
compared because they are outside the BPB/extended-BPB region and may differ.

## Safety and limitations

- No writes, repair, or mount-time validation are performed.
- The audit is not a substitute for validating boot code or executing it.
- It does not verify bootloader behavior, cryptographic integrity, or all
  reserved-sector contents.
- Device read failures propagate to the caller.
- The aggregate `audit_volume` report includes this result alongside the
  existing FAT, FSInfo, directory-tree, and cluster-ownership reports.

## Regression coverage

Tests cover a matching backup, a BPB mismatch, an out-of-range backup pointer,
aggregate report integration, and no-write behavior for the explicit audit.
