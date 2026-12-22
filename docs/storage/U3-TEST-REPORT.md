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

## CI

The branch workflow runs Zig formatting, the storage unit-test target, existing U1 ABI/runtime tests, Rust host tests, and the existing AArch64/ARMv7-A U1 builds. Results must be read from the branch's GitHub Actions run before declaring those checks passed.

## Not covered / release blockers

- Physical controller discovery, block reads/writes, DMA, interrupts, and cache coherency.
- Power-loss guarantees or atomicity of physical-sector writes.
- General filesystem allocation, directory and file operations, and format validation.
- Kernel file/resource handles and storage syscalls.
- Userspace storage utilities and QEMU storage-device integration.

Therefore this branch is a storage/VFS substrate milestone, not completion of the full U3 mission. The missing kernel interfaces are itemized in STORAGE-ABI.md.
