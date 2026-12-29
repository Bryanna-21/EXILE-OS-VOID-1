# U8 — Application Runtime Foundation

## Metadata and packages

zig/runtime/manifest.zig parses bounded application metadata and validates identifiers, versions, executable paths and declared permissions. zig/runtime/package.zig validates the NBLPKG1 envelope, version, lengths and CRC32 trailer. CRC32 detects accidental corruption; it is not a signature and does not establish publisher identity or package authenticity.

The registry stores installed metadata in a fixed-capacity in-memory registry. The parser does not extract or install executable files. NBI v1 is a separate system-bundle format containing kernel/init payloads and an initramfs seed; the kernel does not yet mount that USTAR seed.

## Execution boundary

The Rust kernel validates and loads the embedded Zig init ELF, supports bounded parent/child process lifecycle and loads private child copies of the embedded init ELF for the boot supervisor. This is not a general executable-buffer or package-to-process loader. zig/runtime/lifecycle.zig still requires an explicit application launch/stop backend and returns ExecutionUnavailable when none is attached.

## Permissions

Manifest permissions and the Zig policy helper are userspace declarations/filters only. They are not independently enforced by the kernel and must not be described as an application sandbox. Kernel-owned process capabilities protect the existing block/file/IPC/network/input/GPU syscall surfaces.

## Remaining work

A real application installer requires package extraction, authenticated metadata, atomic filesystem updates and rollback. General package-to-ELF execution requires a versioned exec/launch ABI, executable file loading and process policy. These are separate from the currently qualified embedded-init supervisor path.
