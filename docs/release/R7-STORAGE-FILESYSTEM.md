> **Historical R7 storage snapshot:** This report predates the later K6 storage/VFS integration, FAT32 support, partition discovery and QEMU reboot/cross-architecture persistence qualification. Current status is in FILESYSTEM-FORMATS.md, VFS-DESIGN.md and K8-INTEGRATION-AND-QUALIFICATION.md.

# R7 — Storage and Filesystem Implementation Status

## Implemented in this branch

### Bounded persistent NebulaFS v1 core (R7-B, kernel-independent)

- Added `src/fs.rs`, a no-allocator filesystem core over a sector-device trait.
- Provides a formatted superblock, version check, metadata checksums, bounded root directory (32 entries), validated names, fixed four-sector file extents, create/read/write/list/remove operations, and mount-time metadata validation.
- Host tests cover unmount/remount data persistence, directory listing/removal, traversal-name rejection, and invalid superblocks.
- This first format is intentionally bounded: no subdirectories, no file growth beyond 2 KiB, no free-space allocator, no journaling or power-loss atomicity, and no live kernel VFS/syscall integration yet.


### Kernel block-sector write path (partial R7-A)

- The existing QEMU VirtIO-MMIO v1 block driver now supports one-sector writes as well as reads.
- Writes use the existing bounded, single-request polling queue and the VirtIO block OUT request type.
- The block driver accepts only a kernel-owned 512-byte buffer; it does not receive a userspace pointer.
- Kernel syscall 14 validates the complete 512-byte source range against the calling process's readable mappings, copies the bytes into a kernel-owned sector buffer, and serializes the device operation.
- Zig ABI constant and `writeBlockSector` wrapper are synchronized with the Rust syscall number.
- Existing syscall 13 read behavior remains unchanged.

## Verification state

The branch's hosted workflows are running against the current commit. No passing result is claimed until GitHub reports completion for that exact head. A successful compile or host fixture is not a QEMU disk-write persistence test.

## Not yet implemented

This is not a completed R7 milestone. In particular:

- No general multi-request asynchronous block queue, interrupt completion, timeout recovery, reset/reinitialization or device shutdown path.
- The driver still targets the existing legacy VirtIO-MMIO v1 transport and uses a serialized polling queue.
- No general-purpose hierarchical filesystem, free-space allocator, journaling, or interrupted-operation recovery. The bounded NebulaFS v1 root-directory core is present, but is not mounted by the running kernel.
- No writable VFS/file descriptor syscall interface or process-owned file handles.
- No Zig storage service or root-filesystem mount during boot.
- No QEMU format/mount/write/reboot/read acceptance test; persistent survival has not been demonstrated.

## Safety and compatibility

The existing block-read syscall number and behavior are preserved. The new write syscall is additive. All user-memory validation remains in the kernel, and device I/O is performed only with a kernel-owned fixed-size sector buffer. The current driver and syscall path remain single-core/single-queue and must not be treated as SMP-safe.

## Next R7 work

1. Add block-device discovery and a validated writable block backend abstraction.
2. Extend NebulaFS with allocation/journaling and integrate its block-device adapter into the running kernel.
3. Add kernel-owned file handles and process-local descriptor semantics with cleanup on process reap.
4. Integrate a Zig storage service and boot-time root mount only after the kernel ABI exists.
5. Add QEMU disk-image tests that verify data after a full reboot and inject invalid/interrupted metadata.
