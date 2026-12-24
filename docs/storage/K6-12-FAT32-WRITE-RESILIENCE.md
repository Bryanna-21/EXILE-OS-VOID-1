# K6.12 — FAT32 mirrored metadata write resilience

## Implemented

- Preserve the existing primary-first allocation/link and secondary-first free ordering.
- Snapshot the original sector contents before updating each FAT copy.
- If a later FAT-copy write returns an I/O error, attempt to restore previously written sectors in reverse order.
- Preserve unrelated FAT entries and each copy's reserved high nibble by restoring the complete original sector.
- Add a one-shot fault-injecting block device and a regression test that fails the second mirror write and verifies that the first copy is restored.

## Guarantees and limits

This is best-effort rollback for a reported runtime I/O error. It cannot guarantee recovery if rollback writes also fail, and it cannot protect against reset or power loss between writes. It is not a journal, transaction protocol, durable write barrier, or crash-atomic update. The current block-device flush behavior is unchanged.

## Validation

The branch must pass the repository's exact-head host, formatting, Clippy, Zig, ARM build and QEMU workflows before merge. No physical-media qualification is claimed.
