# VFS Design

## Implemented

The Rust VFS is fixed-capacity and allocation-free:

- Up to 32 process-owned open descriptors.
- Absolute paths are bounded by 128 bytes; path and component validation is performed by the filesystem backend.
- Descriptor ownership is checked on every operation; descriptors are closed on process teardown.
- Open flags include read-only, write-only, read/write, create, truncate and append.
- Reads, writes, seek, close and directory iteration dispatch through a filesystem trait.
- The FAT32 backend supports nested directory lookup, bounded VFAT names, file and directory creation/removal, unlink, same-parent directory rename and regular-file moves between directories.
- NebulaFS v1 remains a bounded root-directory format; it does not provide nested directories.
- The kernel exposes file open/read/write/seek/close/read-directory syscalls and Zig ABI declarations. The syscall boundary validates user ranges and copies data through kernel-owned buffers.

The separate Zig mount/path registry in `zig/storage/vfs.zig` is an in-process path-resolution component. It is not the Rust kernel's mounted filesystem instance and does not independently provide privileged block I/O.

## Filesystem and lifecycle limits

- FAT32 names are bounded by the VFS name buffer and a two-record VFAT long-name sequence.
- Cross-parent directory moves remain unsupported because safely updating `..` and preventing cycles requires a dedicated transaction.
- Sparse files, hard links, ACLs, and general-purpose inode/dentry caching are not implemented.
- FAT32 metadata changes use bounded write batches and best-effort rollback for reported write failures. They are not journaled or crash-atomic.
- Closing a descriptor is not a durable flush guarantee. The current VirtIO transport does not negotiate `VIRTIO_BLK_F_FLUSH`.
- The fixed descriptor table and single mounted VFS instance are serialized by the current single-core kernel; mount namespaces and per-process filesystem namespaces are not implemented.

## Rename and move semantics

Rename resolves and validates both parent paths, rejects destination collisions, preserves the source short-entry metadata and cluster chain, writes the destination LFN/short entry, and then retires the source directory entries. This favors retaining file data over avoiding duplicate links if later cleanup fails.

Regular files may move between directories. Directories may be renamed within their existing parent; cross-parent directory moves are rejected. These operations do not claim crash atomicity or durability beyond the block-device contract.
