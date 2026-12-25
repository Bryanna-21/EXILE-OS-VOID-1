# K6.22 — FAT32 directory file-chain audit

## Scope

K6.22 adds `Fat32::audit_directory_file_chains(first_cluster)`, a caller-invoked, read-only pass over regular files directly contained in one directory.

## Report

The returned `FatDirectoryFileChainAuditReport` includes:
- Number of regular-file entries scanned.
- Number of empty files with no first cluster.
- Number of complete chains too short for their declared file sizes.
- Number of cyclic chains.
- Number of malformed file entries with invalid attributes or cluster references.

Invalid FAT links and block-device I/O errors propagate to the caller. Deleted entries, VFAT records, volume labels, and subdirectory entries are not treated as regular files by this pass.

## Constraints

The audit scans one directory chain only. It does not recurse into child directories, detect cross-linked clusters, prove global cluster ownership, identify orphaned allocations, repair metadata, or run during mount. It is not a complete filesystem checker.
