# K6.24 — FAT32 cluster ownership audit

## Delivered

K6.24 adds `Fat32::audit_cluster_ownership`, a caller-invoked, read-only
cluster ownership scan.

- Uses a caller-provided bitmap sized to at least
  `ceil(cluster_count / 8)` bytes; the required prefix is cleared before use.
- Marks every cluster in the chain of each visited directory and regular file.
- Uses a fixed 16-frame directory traversal stack; no heap allocation is used.
- Counts repeated cluster references, including cross-links and cycles
  encountered while following file chains.
- Compares marked ownership against the primary FAT.
- Reports orphaned allocated clusters only for a complete scan starting at the
  volume root. For subtree scans, repeated references, malformed entries,
  invalid FAT values, or depth truncation, the orphan total is `None`.
- Rejects undersized workspaces before scanning and propagates block-device
  errors and invalid FAT-chain errors.
- Does not write to the volume and is not called during mount.

## Tests added

- Complete root scan marks the root directory and file chains and reports no
  orphaned allocations.
- A deliberately allocated, unreferenced cluster is reported as an orphan.
- Two directory entries referencing the same file chain are reported as a
  repeated ownership reference, and the orphan total is withheld.
- An undersized workspace is rejected.

## Boundaries

This is not a repair facility and does not change FAT metadata. It does not
provide journaling, crash atomicity, or recovery. The traversal depth is capped
at 16 directories. A non-root starting point cannot produce a volume-wide
orphan count. Any incomplete traversal withholds the orphan total rather than
claiming completeness. The primary FAT remains the source for allocation
classification; mirror reconciliation remains a separate explicit audit.

## Validation status

CI validation is pending on the pull request's final head. This report does not
claim physical-device validation or production filesystem qualification.
