# K6.26 — FAT32 child-directory link audit

## Purpose

K6.26 extends the bounded directory-tree audit to verify the structural
self/parent links stored in each visited child directory. These records are
not returned by the ordinary directory iterator, so they were not covered by
the earlier file-chain and directory-reference checks.

## Behavior

For each child directory reached during audit_directory_tree:

- The first short entry must be the directory entry named ".", marked as a
  directory, with no reserved attribute bits, and its cluster must equal the
  child's first cluster.
- The second short entry must be "..", marked as a directory, with no
  reserved attribute bits, and its cluster must equal the containing
  directory's first cluster.
- The volume root is exempt because FAT32 root directories do not require a
  "." / ".." pair.
- Invalid self links and invalid parent links are counted separately in
  FatTreeAuditReport.

The audit reads only the first sector of each child directory and is performed
as part of the explicit audit_directory_tree call. It is not run at mount or
during normal file operations.

## Safety and limitations

This is read-only validation. It does not rewrite malformed records, repair
directory metadata, validate every unrelated entry in the first sector, or
provide journaling, crash atomicity, or physical-device qualification. Existing
directory depth and cluster-chain traversal limits remain in force.

## Tests

Host tests cover a directory created with valid self/parent records and a
corrupted ".." reference. The latter verifies that the audit reports the
parent-link discrepancy and does not modify the sector.
