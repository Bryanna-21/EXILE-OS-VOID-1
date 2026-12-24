# K6.19 — FAT32 directory audit

## Scope

K6.19 adds a caller-invoked, read-only audit for one directory chain. It is
complementary to K6.17's primary FAT table audit and K6.18's individual-chain
audit.

## Report

`FatDirectoryAuditReport` reports:
- Directory slots scanned and active/deleted entries.
- VFAT long-name records and volume-label records.
- Malformed LFN sequences.
- Invalid short-entry attributes or cluster references.
- Whether an end-of-directory marker was encountered.

## Constraints

The audit uses a sector buffer and fixed two-record VFAT scratch space. It
propagates device I/O and corrupt directory-chain errors. It does not recurse
into child directories, detect cross-linked ownership between separate files,
prove reachability of all allocated clusters, or modify directory metadata.
Mount behavior is unchanged.
