# Nebula Mobile kernel storage milestones

## 2026-12-24 — K6.11

Added bounded VFAT-aware rename and regular-file moves between directories.
Destination entries are written before old namespace entries are retired.
Same-parent directory rename is supported; cross-parent directory moves are
rejected pending safe `..` maintenance and cycle detection.

This is an experimental filesystem milestone, not a claim of journaled or
crash-atomic metadata updates. See
[ K6.11 implementation report ](K6-11-VFAT-RENAME-MOVE.md) for scope and limits.


## 2026-12-25 — K6.12

Added best-effort rollback of earlier FAT-copy sector writes when a later mirrored
FAT update reports an I/O error, plus fault-injection coverage that verifies the
primary copy is restored after a secondary-copy failure. This does not provide
crash atomicity, journaling, or a guarantee when rollback itself fails.


## 2026-12-25 — K6.13

Added bounded FAT32 FSInfo parsing and best-effort maintenance of free-cluster and next-free hints. Invalid FSInfo signatures disable the advisory feature without preventing a valid FAT32 volume from mounting; allocation decisions continue to consult the FAT itself. FSInfo write failures do not invalidate successful FAT mutations.


## 2026-12-25 — K6.13

Added validated FAT32 FSInfo parsing and best-effort free-count/next-free hint
maintenance. Valid hints guide the allocation scan but never replace checking
the authoritative FAT. Invalid FSInfo signatures disable the feature without
blocking mount; failed FSInfo writes do not fail successful FAT mutations.
