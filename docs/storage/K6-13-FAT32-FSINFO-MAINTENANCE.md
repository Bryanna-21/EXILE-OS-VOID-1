# K6.13 — FAT32 FSInfo hint maintenance

## Implemented

- Parse the BPB FSInfo sector pointer and require it to reference the reserved region.
- Validate the three FAT32 FSInfo signatures before trusting any hint.
- Treat unknown/out-of-range free counts as unknown and invalid next-free values as a scan starting point.
- Seed the allocator scan from a valid next-free hint while continuing to check the authoritative FAT entry before allocation.
- Decrement known free counts and advance the next-free hint after successful allocation.
- Increment known free counts and point the next-free hint at the released chain after successful full-chain release.
- Persist FSInfo with sector read-modify-write, preserving unrelated bytes.
- Keep FAT operations successful when an advisory FSInfo write fails; mark the in-memory free count unknown.
- Add host tests for valid hints, allocation persistence, free-count restoration, and invalid-signature fallback.

## Guarantees and limits

FSInfo is advisory metadata, not an allocation authority. The allocator always checks FAT entries. A stale or invalid FSInfo count is not used to decide whether space exists. The implementation does not perform a full FAT scan to reconstruct free counts, repair divergent FAT copies, or provide journaled/crash-atomic updates. If FSInfo persistence fails, the FAT mutation remains successful and the cached count becomes unknown. No physical-media qualification is claimed.

## Validation

The exact branch head must pass host tests, rustfmt, Clippy, Zig userspace, toolchain checks, and both ARM QEMU workflows before merge.
