# U3 Test Report

## Scope tested

The U3 branch adds host-testable Zig storage primitives:
- Block-device transfer validation.
- Device-unavailable and out-of-range error handling.
- Absolute path canonicalization and traversal rejection.
- Longest-prefix mount resolution and mount removal.
- Configuration journal save/load across repeated operations.
- CRC validation and fallback to the previous valid configuration slot after corruption.

## Test backend

Tests use fixed-size in-memory byte arrays behind the same block-device callbacks used by a future driver adapter. The fixture is explicitly test-only. No physical storage controller is discovered or exercised.

## CI results

Validated on branch commit 075645bff791136787d2c6644201693975e3caa7:

- Zig userspace U1 workflow run 51037004280: passed on both AArch64 and ARMv7-A matrix jobs. Each job passed Zig formatting, U1 tests, all six storage tests, Rust/Zig ABI checks, Rust host compatibility tests, userspace ELF build, architecture/entry-point checks, and unresolved-symbol validation.
- Quality workflow run 51037013424: passed Zig formatting, Rust formatting, Zig host tests, and Rust host tests.
- Host checks run 51037013421: passed formatting, Rust host tests, and Clippy.
- Zig kernel run 51037013376 and Zig toolchain run 51037013578: passed.
- ARM build/QEMU run 51037004379: both AArch64 and ARMv7-A kernel builds and QEMU self-tests passed. This is the existing kernel boot acceptance suite, not a storage-controller or filesystem integration test.

An earlier QEMU run on the same source revision had one timing-sensitive AArch64 scheduler self-test fail; a separate run on that revision passed both architecture boots and the acceptance matrix. A retry of the failed run was also started. No U3 storage code changes Rust kernel behavior.

These results validate the current host-testable substrate and cross-architecture U1 build compatibility. They do not verify physical storage or a userspace filesystem service.

## Not covered / release blockers

- Physical controller discovery, block reads/writes, DMA, interrupts, and cache coherency.
- Power-loss guarantees or atomicity of physical-sector writes.
- General filesystem allocation, directory and file operations, and format validation.
- Kernel file/resource handles and storage syscalls.
- Userspace storage utilities and QEMU storage-device integration.

Therefore this branch is a storage/VFS substrate milestone, not completion of the full U3 mission. The missing kernel interfaces are itemized in STORAGE-ABI.md.
