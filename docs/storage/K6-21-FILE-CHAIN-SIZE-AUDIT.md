# K6.21 — FAT32 file-chain size audit

## Scope

K6.21 adds `Fat32::audit_file_chain(first_cluster, file_size_bytes)`, a caller-invoked, read-only check that compares a file's declared logical length with the capacity of its FAT allocation chain.

## Report

The returned `FatFileChainAuditReport` includes:
- The first cluster and declared file size.
- The volume's cluster size in bytes.
- The minimum number of clusters required for the declared file size.
- The number of allocated clusters when the chain terminates normally.
- Whether the chain is complete and whether it has enough clusters for the file size.

A cycle is reported as an incomplete chain with an unknown allocated-cluster count. Invalid FAT links and device I/O errors propagate from the existing chain audit. An empty file with first cluster zero is accepted; a non-empty file with first cluster zero is rejected.

## Interpretation

A chain that terminates normally but contains fewer clusters than required is reported as too short. Additional allocated clusters are not treated as corruption because FAT32 may retain allocation beyond the current logical end of file.

## Constraints

This is a per-file primitive. It does not scan a directory, recurse into subdirectories, verify file contents, detect cross-linked clusters, or establish global cluster ownership. It performs no writes, repairs, or mount-time scans. It is not a complete filesystem checker.
