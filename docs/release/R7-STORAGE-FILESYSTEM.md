# R7 — Storage and Filesystem Implementation Status

## Implemented in this branch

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
- No general on-disk filesystem, directory hierarchy, allocation map, metadata validation/recovery, or interrupted-operation recovery.
- No writable VFS/file descriptor syscall interface or process-owned file handles.
- No Zig storage service or root-filesystem mount during boot.
- No QEMU format/mount/write/reboot/read acceptance test; persistent survival has not been demonstrated.

## Safety and compatibility

The existing block-read syscall number and behavior are preserved. The new write syscall is additive. All user-memory validation remains in the kernel, and device I/O is performed only with a kernel-owned fixed-size sector buffer. The current driver and syscall path remain single-core/single-queue and must not be treated as SMP-safe.

## Next R7 work

1. Add block-device discovery and a validated writable block backend abstraction.
2. Implement and test a versioned persistent filesystem with directory and file operations.
3. Add kernel-owned file handles and process-local descriptor semantics with cleanup on process reap.
4. Integrate a Zig storage service and boot-time root mount only after the kernel ABI exists.
5. Add QEMU disk-image tests that verify data after a full reboot and inject invalid/interrupted metadata.
