# K6.20 — FAT32 FSInfo consistency audit

## Scope

K6.20 adds `Fat32::audit_fsinfo`, a caller-invoked, read-only comparison of
advisory FSInfo hints with the primary FAT.

## Report

The report includes:
- Whether an FSInfo sector is present and its signatures are valid.
- The recorded free-cluster count when it is known and in range.
- The actual free-cluster count obtained by scanning the primary FAT.
- Whether the recorded and actual free counts agree.
- The next-free cluster hint when it is in range, and whether that cluster is
  actually free in the FAT.

## Constraints

Absent, malformed, unknown, or out-of-range FSInfo hints are reported as
unknown. The primary FAT remains authoritative. The audit does not write to
FSInfo or the FAT, does not repair stale hints, and is not invoked during mount.
It is not a global filesystem integrity checker and does not establish chain
ownership or directory reachability.
