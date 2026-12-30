# U8 — Application Runtime Foundation

## Metadata and packages

zig/runtime/manifest.zig parses bounded application metadata and validates identifiers, versions, executable paths and declared permissions. zig/runtime/package.zig validates the NBLPKG1 envelope, version, lengths and CRC32 trailer. CRC32 detects accidental corruption; it is not a signature and does not establish publisher identity or package authenticity.

The registry stores metadata in a fixed-capacity in-memory registry. K8 runs this registry in a resident runtime service process; it validates and registers built-in launcher, settings and terminal manifests. The parser does not extract or install executable files. NBI v1 is a separate system-bundle format containing kernel/init payloads and an initramfs seed; the kernel does not yet mount that USTAR seed.

## Execution boundary

The Rust kernel validates and loads the embedded Zig init ELF, supports bounded parent/child process lifecycle and loads private child copies of the embedded init ELF for the boot supervisor. K8 wires the service supervisor to launch, heartbeat, terminate, wait/reap and restart resident system workers. This is not yet a general application executable loader: zig/runtime/lifecycle.zig still requires an application launch/stop backend and returns ExecutionUnavailable when none is attached.

## Permissions

Manifest permissions and the Zig policy helper are userspace declarations/filters only. They are not independently enforced by the kernel and must not be described as an application sandbox. Kernel-owned process capabilities protect the existing block/file/IPC/network/input/GPU syscall surfaces.

## Remaining work

K9 must attach the lifecycle manager to a real executable launch backend, define a bounded exec ABI, load executable files from storage, enforce kernel-backed app capabilities, extract packages safely, authenticate publisher metadata and apply updates atomically with rollback. The K8 resident-service supervisor is not a substitute for package-to-process execution.
