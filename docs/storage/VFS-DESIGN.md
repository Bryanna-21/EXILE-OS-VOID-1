# VFS Design

## Implemented

The initial VFS core is bounded and allocation-free:

- Up to eight mount registrations.
- Canonical absolute paths stored in registry-owned fixed buffers.
- Repeated separators and dot components are normalized.
- Parent traversal, relative paths, and embedded NUL bytes are rejected.
- Resolution selects the longest mount prefix and checks path-component boundaries (/data does not match /database).
- Mount and unmount operations reject duplicates and unknown mount points.

The kernel-backed VFS descriptor table now dispatches through a mounted filesystem implementation. K6.5 mounts NebulaFS v1 or FAT32 by on-disk signature/partition metadata and exposes the selected backend through the same process-owned file descriptor syscalls. K6.6 adds FAT32 traversal through existing directories, regular-file creation, cluster allocation, file growth, and directory-chain extension; the syscall ABI is unchanged.

## Deferred until filesystem and kernel contracts exist

Still deferred: inode/dentry caches, nested mount namespaces, mount lifecycle callbacks, and per-process namespace isolation. FAT32 supports traversal of existing directory trees with 8.3 names, regular-file creation, read/write/growth, truncation, and directory-chain extension. Cross-directory directory moves, journaling, crash-atomic metadata updates, and sparse files remain unsupported. Same-directory directory rename and cross-directory regular-file moves are covered by FAT32 host tests. FAT32 host tests cover metadata persistence and mirrored FAT updates; QEMU exercises the userspace file-syscall round trip on AArch64 and ARMv7-A. NebulaFS v1 retains its bounded root-directory create/read/write behavior.

These must be added with a real filesystem vtable and a kernel resource-handle ABI. The implementation must not translate arbitrary userspace pointers directly into kernel block I/O.


## K6.11 rename and move semantics

Rename resolves both parent directories and validates the destination component
against the VFAT name rules. It rejects an existing destination, preserves the
source short-entry metadata and cluster chain, writes the destination LFN
sequence plus short entry, and then marks the old LFN and short entries deleted.
This ordering favors preserving file data over avoiding duplicate links if a
later metadata write fails.

Regular files may move between directories. Directories may be renamed within
their existing parent; moving a directory across parents is explicitly rejected
until the implementation can update `..` safely and prevent cycles. The
operation does not claim crash atomicity or durability beyond the block-device
contract.
