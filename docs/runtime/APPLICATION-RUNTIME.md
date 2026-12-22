# U8 — Application Runtime Foundation

## Metadata and packages

`zig/runtime/manifest.zig` parses a bounded UTF-8-like ASCII key/value manifest with required ID, name, semantic version and absolute executable path. Unknown keys, duplicate keys, traversal-like executable paths, invalid versions and unknown permission names are rejected.

`zig/runtime/package.zig` validates the NBLPKG1 envelope, version, metadata/payload lengths and a CRC32 trailer. CRC32 detects accidental corruption; it is not a signature and does not establish publisher identity or package authenticity.

`registry.zig` stores installed metadata in a fixed-capacity in-memory registry. The package parser does not extract or install executable files because the kernel/VFS has no userspace file API.

## Execution boundary

`lifecycle.zig` requires an explicit launch/stop backend. With no backend attached, launch returns `ExecutionUnavailable`; it does not mark a process as running. The current Rust kernel has no independent ELF loader, process-create syscall, dynamic address spaces, process handles or wait API. The existing linked-in user test payload is not a general application loader.

## Permissions

Manifest permissions and the policy helper are userspace declarations/filters only. They are not enforced by the kernel and must not be described as an isolation or security boundary.

## Next kernel work

A real runtime depends on dynamic VM/address-space management, a versioned exec ABI, safe user-memory access, process IDs/handles, IPC, filesystem handles and kernel-enforced capabilities. These are tracked in issue #9.
