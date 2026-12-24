# K6.16 — FAT32 mirror consistency inspection and explicit repair

## Scope

K6.16 follows the K6.15 power-loss qualification. It adds a read-only way to identify divergent FAT copies and a deliberately explicit repair primitive. It does not make mount self-healing.

## API

- `FatMirrorReport` reports the number of FAT sectors compared, the number of sectors that differ, and the first differing sector index.
- `Fat32::inspect_fat_mirrors` compares every sector in the primary and secondary FAT copies using two fixed sector buffers. It performs no writes.
- `FatMirrorRepairReport` reports sectors examined and sectors copied.
- `Fat32::repair_secondary_fat_from_primary` first completes a read-only comparison, then copies differing sectors from the primary FAT to the secondary FAT. It is only called explicitly by a caller; mount never calls it.
- Mirror operations return `Unsupported` when the volume has fewer than two FAT copies.

## Safety boundary

The existing allocation path treats the primary FAT as authoritative. Explicit repair therefore requires the caller to choose that source knowingly. A divergent secondary copy may contain information absent from the primary; copying the primary over it is destructive. The implementation does not infer which copy is correct by comparing individual entries or walking file chains.

The initial scan detects read errors before the first repair write, but the repair pass rereads sectors; a later read or write error can occur after earlier sectors have been copied. Repair is a sequence of sector writes, not a transaction. An interruption can leave a partially repaired secondary FAT. The operation does not provide journaling, atomicity, flush durability, or semantic validation of the primary FAT. After a successful repair, callers should invoke inspection again and independently validate filesystem consistency before resuming writes.

## Tests

- Detects a single divergent FAT sector and reports its index.
- Confirms inspection leaves the secondary sector unchanged.
- Explicitly repairs a divergent secondary sector and verifies a subsequent scan reports no differing sectors.
- Confirms mount leaves divergent copies untouched.
- Simulates power loss during explicit repair and verifies that the secondary copy can remain only partially updated.

Host tests model the block-device interface. They are not physical storage, controller-cache, or handset power-loss qualification.
