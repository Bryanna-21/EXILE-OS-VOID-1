# K6.25 — Unified FAT32 volume audit

## Purpose

K6.25 provides one explicit entry point for running the read-only FAT32
integrity checks accumulated in K6.16–K6.24. It reduces caller orchestration
without hiding the individual findings.

## API

`Fat32::audit_volume(&mut ownership_workspace)` returns
`FatVolumeAuditReport`, containing:

- `fat_table`: primary FAT entry classification.
- `fat_mirror`: mirrored-copy comparison, or `None` for a single-FAT volume.
- `fsinfo`: advisory FSInfo signature and hint validation.
- `directory_tree`: bounded nested directory and file-chain checks.
- `cluster_ownership`: repeated references and eligible root-volume orphan count.

The caller must supply the bitmap workspace required by K6.24. An undersized
workspace returns the existing validation error before the ownership scan.

## Execution and safety

The operation performs multiple independent reads/scans. It is not called by
mount, boot, or normal filesystem operations. It performs no writes and does
not invoke any repair operation. Each component report is preserved so a
caller can identify which check found a discrepancy.

A successful return is not a guarantee that the filesystem is universally
healthy. Existing component limitations remain, including bounded directory
depth, no journaling, no crash-atomic metadata updates, no automatic recovery,
and no physical-device qualification. Mirror divergence and stale FSInfo hints
are reported, never silently fixed.

## Validation

Host tests cover a consistent fixture and a deliberately divergent secondary
FAT. The divergence test confirms the aggregate audit reports the mismatch
without repairing the secondary copy. Repository CI remains the qualification
gate for the submitted branch.
