# VFS Design

## Implemented

The initial VFS core is bounded and allocation-free:

- Up to eight mount registrations.
- Canonical absolute paths stored in registry-owned fixed buffers.
- Repeated separators and dot components are normalized.
- Parent traversal, relative paths, and embedded NUL bytes are rejected.
- Resolution selects the longest mount prefix and checks path-component boundaries (/data does not match /database).
- Mount and unmount operations reject duplicates and unknown mount points.

The registry maps a mount path to a filesystem identifier. It does not yet dispatch file operations. There is no kernel-backed file descriptor or handle ABI to use for such dispatch.

## Deferred until filesystem and kernel contracts exist

The following are not implemented: inode/dentry caches, file open/close, read/write/seek, metadata, create/unlink/rename, mkdir/rmdir, directory iteration, permissions, mount lifecycle callbacks, and per-process namespace isolation.

These must be added with a real filesystem vtable and a kernel resource-handle ABI. The implementation must not translate arbitrary userspace pointers directly into kernel block I/O.
