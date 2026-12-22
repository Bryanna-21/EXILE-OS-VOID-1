# Filesystem Formats and Persistent Data

## General-purpose filesystem status

No general-purpose on-disk filesystem format is implemented by this U3 branch. Nebula Mobile currently has no block controller driver, no kernel block-I/O syscall, and no file/resource-handle syscall. Consequently, ext2, FAT, and other disk formats are not mounted or advertised as supported.

## Configuration journal format

zig/storage/config_store.zig implements a small purpose-specific two-slot journal, not a general filesystem.

Each slot occupies exactly one device sector:
- 4-byte little-endian magic (NCFG).
- 4-byte wrapping generation counter.
- 4-byte payload length.
- 4-byte CRC32 of payload.
- Payload bytes, followed by zero padding.

Writes target the inactive slot. Reads validate magic, bounds, and CRC, then choose the newest valid generation using serial-number arithmetic. If the newest slot is corrupt, the prior valid slot remains eligible.

The journal requires a sector size greater than 16 bytes and two consecutive sectors. Its atomic-update guarantee depends on the backend providing atomic single-sector writes; this is not established for physical hardware. A caller supplies a sector-sized scratch buffer and an output buffer, so the code does not allocate memory implicitly.

## Limitations

- Configuration payload is limited to one sector minus the 16-byte header.
- No encryption, access-control policy, wear leveling, bad-block management, or multi-sector transaction protocol is provided.
- A memory fixture proves algorithmic behavior only. It is not physical persistence verification.
