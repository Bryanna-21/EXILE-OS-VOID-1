# Nebula Mobile Storage Architecture

## Current implementation boundary

This document describes the U3 storage substrate committed on the U3 branch. It is not a claim that the current kernel can enumerate or access physical storage.

The Rust kernel currently implements only YIELD, SLEEP, EXIT, TICKS, and WRITE syscalls. It has no block-I/O, file, directory, mount, resource-handle, or device-enumeration syscall. The platform code currently initializes the QEMU PL011 UART and GICv2. The FDT parser currently extracts RAM, CPU, PSCI, and GIC information; it does not enumerate storage controllers.

## Implemented Zig substrate

- zig/storage/block.zig: checked sector-oriented block-device contract. It validates geometry, exact transfer-buffer lengths, range bounds, availability, and read-only state before calling a backend.
- zig/storage/vfs.zig: fixed-capacity mount registry, absolute-path canonicalization, traversal rejection, mount-boundary matching, and longest-prefix mount resolution.
- zig/storage/config_store.zig: two-slot, CRC32-protected configuration journal over the block-device contract. It selects the newest valid generation and can fall back to the previous slot after a corrupt newest record.
- zig/storage/tests.zig: host-side tests using explicit in-memory fixtures. These are test devices, not physical hardware.

## Layer boundaries

1. A hardware driver discovers and owns a real controller.
2. A block adapter exposes sector geometry and checked read/write operations.
3. A filesystem implementation owns on-disk allocation, metadata, directories, and file contents.
4. The VFS resolves paths and dispatches operations to mounted filesystem instances.
5. A kernel syscall/resource ABI safely exposes authorized operations to userspace utilities.

Only the checked block contract, mount/path registry, and configuration journal are implemented in this branch. A hardware driver, on-disk general-purpose filesystem, filesystem operation dispatch, and userspace syscall client are not implemented because the current kernel does not expose the required capabilities.

## Test versus hardware status

CI tests use an in-memory block fixture. They validate block contract behavior and configuration journal persistence across operations on the fixture byte array. They do not verify physical media, controller discovery, DMA, cache coherency, power-loss behavior, or hardware write atomicity.
