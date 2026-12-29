# U8 — Package Management

## Current package envelope

NBLPKG1 uses a 16-byte network-order header:
- 8-byte magic: NBLPKG1 followed by a zero byte.
- 16-bit format version (currently 1).
- 16-bit manifest byte length.
- 32-bit payload byte length.

The payload ends with a 32-bit CRC32 of its preceding bytes. Metadata is validated using the application manifest parser. The current maximum manifest is 1024 bytes and the maximum payload is 16 MiB.

## Security and installation limits

CRC32 is not a digital signature. No signing key, trust store, signature verification, archive extraction, authenticated publisher identity, atomic install/upgrade transaction, rollback or on-disk application registry is implemented. The Zig application registry remains in-memory.

The Rust kernel now provides bounded file open/read/write/seek/close/directory operations and filesystem backends, but the package manager is not connected to those operations as an installer. Do not use NBLPKG1 as a secure distribution format until signatures, trust policy and safe installation are implemented.
