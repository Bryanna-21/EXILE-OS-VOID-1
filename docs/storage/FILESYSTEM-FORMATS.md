# Filesystem Formats and Persistent Data

## NebulaFS v1

NebulaFS v1 is the native, bounded filesystem used by early userspace. It is mounted through the shared VFS and supports a fixed root directory, bounded file data, create/read/write/seek, and directory iteration. It remains the default test format and is never formatted automatically during boot.

## FAT32 interoperability (K6.5)

The shared VFS mount path now detects and mounts either NebulaFS v1 or FAT32 without writing to the medium. FAT32 discovery accepts an MBR partition of type 0x0B/0x0C or a FAT32 superfloppy BPB. Mount validation checks the BPB geometry, FAT capacity, data-region bounds, root cluster, partition extent, and FAT32 minimum cluster count before following on-disk references.

Current FAT32 scope is intentionally conservative:

- Root directory only; nested directory traversal is deferred.
- 8.3 short names are supported; VFAT long-name records are skipped.
- Root directory iteration, file lookup, reads, and in-place writes are supported.
- In-place writes are restricted to the file's existing size and already allocated cluster chain.
- File creation, deletion, rename, truncation, cluster-chain growth, and FAT allocation are not supported.
- FAT metadata is not modified by file writes; data writes use sector read-modify-write.
- The implementation reads the first FAT copy. It does not repair divergent FAT copies or provide journaling.
- Device flush capability depends on the underlying block driver; the current VirtIO transport reports flush as unsupported.

Unsupported operations return an error rather than silently changing filesystem structure. A blank, unrecognized, or malformed medium is left unchanged. FAT32 support does not replace or reformat NebulaFS volumes.

## Configuration journal format

zig/storage/config_store.zig implements a small purpose-specific two-slot journal, not a general filesystem.

Each slot occupies exactly one device sector:
- 4-byte little-endian magic (NCFG).
- 4-byte wrapping generation counter.
- 4-byte payload length.
- 4-byte CRC32 of payload.
- Payload bytes, followed by zero padding.

Writes target the inactive slot. Reads validate magic, bounds, and CRC, then choose the newest valid generation using serial-number arithmetic. If the newest slot is corrupt, the prior valid generation remains eligible.

The journal requires a sector size greater than 16 bytes and two consecutive sectors. Its atomic-update guarantee depends on the backend providing atomic single-sector writes; this is not established for physical hardware. A caller supplies a sector-sized scratch buffer and an output buffer, so the code does not allocate memory implicitly.

## Limitations

- FAT32 currently provides root-only namespace access and does not allocate or extend files.
- Neither filesystem provides journaling, encryption, wear leveling, or bad-block management.
- A memory fixture proves algorithmic behavior only; it is not physical-device persistence verification.
