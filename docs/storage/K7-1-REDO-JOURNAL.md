# K7.1 — bounded storage redo journal

## Scope

K7.1 adds an allocation-free, caller-managed redo journal in
`src/storage_journal.rs`. It is a storage primitive for later filesystem
integration; it does not change FAT32, NebulaFS, VFS, syscall behavior, or the
boot-time mount path.

## Region layout and bounds

A journal occupies a caller-reserved contiguous range on one block device:

1. Header A (one 512-byte sector).
2. Header B (one 512-byte sector).
3. One payload sector per transaction record.

The implementation supports up to `MAX_JOURNAL_RECORDS` records (30 with the
current 512-byte sector/header format). Each record updates exactly one target
sector. Transactions reject empty input, duplicate target LBAs, out-of-device
targets, and targets that overlap the journal's own reserved region.

All memory is fixed-size. No heap allocation, dynamic collection, background
worker, mount-time scan, or automatic journal discovery is introduced.

## Commit protocol

1. Validate all target LBAs and reject a pending committed transaction.
2. Call the device's flush operation before modifying journal media. If flush
   is unsupported, return that error before the first write.
3. Write payload sectors and flush them.
4. Write a checksummed committed header to the inactive header slot and flush.
   This is the transaction commit point.
5. Replay payload sectors to their target LBAs and flush.
6. Write a newer clean header to the other header slot and flush.

The two alternating header sectors preserve the previous valid generation
when a header update is torn. Replaying a committed redo record is idempotent.
If target replay fails, the committed header remains available for recovery.

## Recovery

Recovery reads both headers, validates their checksums and structure, and
selects the highest valid generation. If neither header is valid and media is
not entirely blank, recovery reports corruption. A committed transaction is
preflighted: every target range and every payload checksum is checked before
any target sector is modified. Recovery then replays all records, flushes, and
writes a newer clean header to the other slot.

Recovery is explicit. Callers must run it before beginning new transactions
or exposing data protected by the journal. A pending committed transaction
causes a new commit attempt to return `Busy`.

## Durability contract and limitations

- The device's `flush()` implementation must provide a genuine persistence
  barrier. The journal cannot manufacture durability when a transport does
  not support flush.
- The current VirtIO-MMIO v1 adapter returns `Unsupported` for flush, so this
  journal cannot yet be used for durable transactions on the current QEMU
  storage transport. It will fail before writing.
- The in-memory RamDisk has immediate writes and is suitable for deterministic
  functional tests, not power-loss qualification.
- A sector write is assumed to be either readable as the old or new complete
  sector after a crash. The journal detects torn/corrupt headers and payloads
  with CRC32 but cannot repair arbitrary media corruption or guarantee
  correctness for devices that violate their advertised flush semantics.
- This is a redo primitive, not a filesystem journal integration. No FAT32 or
  NebulaFS metadata operation is currently routed through it.
- No automatic format, journal placement, journal discovery, repair, or boot
  activation is performed. The caller must reserve a non-overlapping region.
- A checksum detects accidental corruption; it is not cryptographic
  authentication.

## Tests

Host tests cover successful commit, clean recovery, rejection of journal
self-overlap and duplicate targets, invalid geometry, payload corruption
rejected before replay, and replay after an injected target-write failure.
