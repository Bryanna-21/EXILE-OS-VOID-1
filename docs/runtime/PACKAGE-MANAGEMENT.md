# U8 — Package Management

## Current package envelope

NBLPKG1 uses a 16-byte network-order header:

- 8-byte magic: `NBLPKG1\0`
- 16-bit format version (currently 1)
- 16-bit manifest byte length
- 32-bit payload byte length

The payload ends with a 32-bit CRC32 of its preceding bytes. Metadata is validated using the application manifest parser. The current maximum manifest is 1024 bytes and the maximum payload is 16 MiB.

## Security and installation limits

CRC32 is not a digital signature. No signing key, trust store, signature verification, archive extraction, path ownership, atomic filesystem update, rollback, upgrade or removal of on-disk files is implemented. The registry is in-memory only.

A real installer requires filesystem read/write/rename/unlink operations and kernel-owned file handles. It also needs authenticated package metadata and a defined trust policy. Do not use this format as a secure distribution format until those are implemented.
