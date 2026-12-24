# K6.18 — FAT32 cluster-chain audit

## Scope

K6.18 adds a caller-invoked, read-only audit for one cluster chain. It builds on
K6.17's entry-level primary-FAT audit without changing mount behavior.

## API

- `FatChainAuditReport` identifies the first cluster, number of clusters visited
  for a valid terminating chain, whether end-of-chain was reached, and whether
  a cycle was detected.
- `Fat32::audit_chain(first)` checks the supplied start cluster and audits its
  FAT links.
- Floyd's tortoise-and-hare algorithm detects cycles using constant auxiliary
  memory; no per-cluster bitmap or heap allocation is required.

## Error behavior

- An invalid starting cluster returns `InvalidArgument`.
- An invalid FAT link returns `Corrupt`.
- Block-device read errors are propagated.
- A detected cycle is returned as a report and is never modified or repaired.

## Limits

This is a single-chain primitive, not a complete filesystem checker. It does
not discover chains from directory entries, verify file sizes against chain
lengths, detect cross-linked ownership between files, identify orphaned
allocated clusters, reconcile FAT mirrors, or validate physical storage.
Mount never invokes the audit. No on-disk writes are performed.
