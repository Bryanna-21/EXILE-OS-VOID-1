# Nebula Mobile Storage Architecture

## Current implementation

The storage stack is a bounded, allocation-free Rust implementation with Zig-side host/storage utilities. The live kernel uses a serialized, polling VirtIO-MMIO v1 block path on the QEMU `virt` platform. The driver uses kernel-owned DMA buffers and exposes sector I/O through `drivers::storage::BlockDevice`. The kernel currently has block-sector read/write syscalls and process-owned file descriptor syscalls; these are not a general hot-plug or asynchronous storage service.

The boot path remains conservative: it probes FDT-described VirtIO-MMIO devices, initializes the supported block transport, and attempts to mount an existing NebulaFS or FAT32 volume from the configured block device. It does not format unknown media. FAT32 is supported by the shared filesystem/VFS implementation and by generated-image host/QEMU tests; the default boot path is not silently changed by partition discovery.

## Layers

1. **Transport:** `src/virtio_blk.rs` implements the legacy VirtIO-MMIO v1 polling queue. `src/virtio_storage.rs` adapts it to the common block-device trait.
2. **Block contract:** `src/drivers/storage/mod.rs` defines 512-byte sector reads/writes and an explicit flush operation. Bounds are checked by adapters and devices.
3. **Partition metadata:** `src/gpt.rs` performs an explicit bounded read-only GPT audit. `src/fat32.rs` contains the historical mounted-volume MBR/EBR audit. `src/partition.rs` provides bounded MBR/EBR/GPT discovery and a `PartitionDevice` view that translates relative LBAs, preserves the absolute LBA offset for BPB validation, and rejects out-of-range requests.
4. **Filesystems:** `src/fat32.rs` implements the bounded FAT32/VFAT reader/writer and explicit integrity audits. `src/fs.rs` implements NebulaFS v1 and the common filesystem adapter.
5. **VFS and process boundary:** `src/fs/vfs.rs` provides fixed-capacity process-owned descriptors and dispatches open/read/write/seek/close/directory iteration to the mounted filesystem. Kernel syscall numbers and Zig ABI wrappers are maintained together.
6. **Zig utilities:** `zig/storage/block.zig`, `zig/storage/vfs.zig`, and `zig/storage/config_store.zig` provide checked in-process contracts, path registry, and a small two-slot configuration journal. These are not substitutes for kernel resource handles or a physical storage service.

## Partition discovery contract

`PartitionTable::discover` is explicit and read-only. MBR primary entries are validated against device capacity; extended partitions are traversed with a fixed 16-EBR limit and logical extents are checked against their container. GPT discovery is accepted only when the primary and backup headers and entry arrays pass the existing bounded audit, the protective MBR is consistent, all partition-entry metadata is valid, and extents do not overlap. Hybrid MBRs are rejected rather than guessed.

The returned table is fixed-capacity (at most 64 discovered partitions); the underlying GPT audit still scans at most 128 on-disk entries. A valid table with more than 64 used partitions is rejected with a capacity error. `PartitionTable::open` creates a `PartitionDevice` that exposes a partition-relative sector range. Every read and write is translated with checked arithmetic and bounded to the partition; flush is forwarded to the underlying device. Discovery does not select a boot volume, mount a filesystem, repair metadata, or alter the existing boot path.

## FAT32 and VFAT

FAT32 supports bounded nested directory traversal, regular-file creation, cluster allocation and release, reads/writes/truncation, directory creation/removal, unlink, rename and supported moves. VFAT long names use a fixed two-record limit and validated UTF-16. FAT mirror and directory metadata write paths use best-effort rollback after reported runtime write failures. Explicit read-only audits cover FAT tables, chains, directory trees, FSInfo, boot sectors, mirrors, MBR/EBR and volume ownership.

These operations are not journaled. A reset or power loss between sector writes can leave divergent FAT copies or partially updated directory metadata. Explicit primary-to-secondary FAT repair is destructive to secondary-only data and is never invoked automatically.

## Explicit redo-journal primitive (K7.1)

`src/storage_journal.rs` provides a bounded caller-managed redo journal with
two alternating checksummed headers and fixed payload sectors. It supports
single-sector target updates, validates all payload checksums before recovery
replay, and leaves a committed log available when target writes fail. The
journal is not yet wired into FAT32, NebulaFS, VFS, or boot. Callers must reserve
a non-overlapping region and invoke recovery before exposing protected data.
Every commit requires the explicit `FlushableBlockDevice::flush_barrier`
capability. The current VirtIO-MMIO v1 adapter does not implement this
capability and cannot host durable journal transactions. See [K7.1 redo journal](K7-1-REDO-JOURNAL.md).

## Device and durability limits

- The current physical driver is the legacy VirtIO-MMIO v1 polling implementation for the QEMU platform; it is serialized for the single-core kernel.
- The transport does not negotiate `VIRTIO_BLK_F_FLUSH`; `flush` returns `Unsupported`. A successful file operation is not a durability barrier.
- There is no general asynchronous queue, interrupt-completion path, timeout recovery/reset, hot-unplug lifecycle, or multi-device storage manager.
- DMA identity mapping and cache-coherency assumptions are platform-specific and are not evidence of phone hardware support.
- The implementation has no general FAT32 journal, copy-on-write metadata transaction, or crash-atomic guarantee.
- Partition discovery is an explicit library API. It is not automatically run by boot and does not change mount selection.
- GPT repair and automatic primary/backup selection are deliberately not implemented.

## Verification

The repository workflows exercise Rust host tests, formatting and Clippy, Zig tests/ABI checks, AArch64 and ARMv7 userspace builds, ARM kernel builds, and QEMU boots. FAT32 and NebulaFS image-backed syscall paths are included in QEMU validation. These tests do not establish behavior on physical phone storage, real DMA/cache implementations, sudden power loss, or hardware with different VirtIO transports.
