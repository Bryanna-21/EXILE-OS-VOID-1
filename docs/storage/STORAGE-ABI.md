# Storage ABI and Kernel Integration

## Current kernel storage ABI

The Rust kernel and `zig/user/abi.zig` share ABI version 1. The constants are checked by the Zig ABI tests and `scripts/check-user-abi.py`.

| Number | Name | Arguments | Implemented behavior |
|---:|---|---|---|
| 13 | `SYS_BLOCK_READ_SECTOR` | `a0 = sector LBA`, `a1 = writable user buffer` | Reads one 512-byte sector; requires the process's block-device read right. |
| 14 | `SYS_BLOCK_WRITE_SECTOR` | `a0 = sector LBA`, `a1 = readable user buffer` | Writes one 512-byte sector; requires the process's block-device write right. |
| 16 | `SYS_FILE_OPEN` | `a0 = NUL-terminated path`, `a1 = open flags` | Returns a process-owned descriptor. |
| 17 | `SYS_FILE_READ` | `a0 = fd`, `a1 = UserFileIo { buffer, length }` | Reads through a kernel-owned bounded staging buffer. |
| 18 | `SYS_FILE_WRITE` | `a0 = fd`, `a1 = UserFileIo { buffer, length }` | Copies user data into a kernel-owned bounded staging buffer before writing. |
| 19 | `SYS_FILE_SEEK` | `a0 = fd`, `a1 = absolute byte offset` | Seeks within the current file size. |
| 20 | `SYS_FILE_CLOSE` | `a0 = fd` | Closes a descriptor owned by the calling process. |
| 21 | `SYS_FILE_READ_DIR` | `a0 = fd`, `a1 = writable UserDirectoryEntry pointer` | Returns one directory entry, 0 at end, or the error sentinel. |

The file I/O request is a 16-byte C-layout structure containing a 64-bit user buffer address and 64-bit length. Directory entries are 32-byte C-layout records containing a 24-byte name buffer, name length, reserved bytes, and file size. Current kernel file transfers are bounded by the filesystem's 2 KiB maximum transfer buffer; paths are bounded to 128 bytes and names to 24 bytes.

The kernel also implements process, IPC, mapping, scheduling and UART syscalls. `SYS_ABI_VERSION = 0` reports ABI version 1. `SYS_SLEEP_REPORT = 15` is an internal timing/test syscall.

## Security and ownership

- Raw block-sector syscalls are capability-gated by a process-scoped read/write grant for the kernel's current VirtIO block device.
- User buffers are checked against the calling process's mapped readable/writable ranges.
- Block I/O uses a fixed 512-byte kernel buffer; arbitrary user pointers are never passed to the VirtIO DMA driver.
- File descriptors are owned by a scheduler/process slot. Access by another owner is rejected.
- Descriptor cleanup runs on process fault/exit before the scheduler slot is reused.
- Filesystem operations are serialized by the current single-core IRQ-masked kernel lock.

## Partition and filesystem boundaries

`src/partition.rs` provides an explicit, read-only partition discovery API and bounded partition-relative block-device adapter. It is a reusable core API; the current boot path still mounts its configured existing volume and does not automatically select a discovered GPT/MBR partition.

The shared VFS can mount NebulaFS v1 or FAT32. NebulaFS v1 is a fixed root-directory format; FAT32 is the general hierarchical backend with bounded VFAT support. Unknown or malformed media is not automatically formatted.

## Limitations

- There are no file/directory syscalls for `mkdir`, `rmdir`, `unlink`, or `rename` yet; these operations exist in the Rust VFS/filesystem APIs but are not exposed through the current userspace syscall ABI.
- There is no userspace `fsync` syscall or durable write barrier. The current VirtIO-MMIO v1 transport does not negotiate `VIRTIO_BLK_F_FLUSH`; VFS close treats unsupported flush as non-fatal, not as proof of durability.
- The block driver is a serialized polling queue for the current single-core QEMU `virt` platform. No general asynchronous queue, interrupt completion, hot-unplug, or multi-device manager exists.
- The ABI does not expose arbitrary block-device handles or partition enumeration to userspace.
- Host/QEMU coverage does not establish physical phone storage, DMA cache coherency, or power-loss behavior.
