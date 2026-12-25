# K6.23 — Bounded FAT32 Directory-Tree Audit

## Scope

K6.23 adds Fat32::audit_directory_tree(first), a caller-invoked, read-only
audit that traverses nested directories and aggregates file allocation-chain
checks. Traversal is iterative and uses a fixed 16-frame stack; it does not
allocate memory dynamically or alter the mounted volume.

## Reported conditions

- Directories and regular files scanned.
- Empty files, files with undersized chains, and files with cyclic chains.
- Invalid file-entry and directory-entry references.
- Directory references that point to an ancestor in the active traversal path.
- Maximum traversal depth and directories skipped at the depth limit.

## Safety and limitations

The audit never repairs entries, changes FAT metadata, updates FSInfo, or runs
during mount. It propagates block-device errors and malformed FAT-chain errors.
Directories beyond the fixed depth limit are counted as skipped. Cycle detection
is limited to references back to the current ancestor path; duplicate sibling
references and global file/directory cross-links are not detected. The report
is not a complete filesystem consistency proof and must not be treated as one.

## Validation target

Host tests cover nested file traversal, ancestor directory-cycle reporting,
and preservation of the read-only contract. The repository's existing host,
quality, Zig userspace, ARM build, and QEMU workflows remain required before
this milestone is considered merge-ready.
