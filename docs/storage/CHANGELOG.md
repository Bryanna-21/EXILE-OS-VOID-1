# Nebula Mobile kernel storage milestones

## 2026-12-24 — K6.11

Added bounded VFAT-aware rename and regular-file moves between directories.
Destination entries are written before old namespace entries are retired.
Same-parent directory rename is supported; cross-parent directory moves are
rejected pending safe `..` maintenance and cycle detection.

This is an experimental filesystem milestone, not a claim of journaled or
crash-atomic metadata updates. See
[ K6.11 implementation report ](K6-11-VFAT-RENAME-MOVE.md) for scope and limits.
