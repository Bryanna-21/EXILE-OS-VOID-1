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

Still deferred: inode/dentry caches, nested mount namespaces, permissions, mount lifecycle callbacks, and per-process namespace isolation. FAT32 currently supports root-only 8.3 lookup/iteration, reads, and in-place writes bounded by the existing file size; allocation, creation, unlink, rename, mkdir/rmdir, long names, and nested directories remain unsupported. NebulaFS v1 retains its bounded root-directory create/read/write behavior.

These must be added with a real filesystem vtable and a kernel resource-handle ABI. The implementation must not translate arbitrary userspace pointers directly into kernel block I/O.
