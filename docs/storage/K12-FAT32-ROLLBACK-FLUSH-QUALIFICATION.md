# K12 — FAT32 rollback and block flush ordering qualification

## Mirrored FAT rollback failure

The FAT32 host suite now covers a two-stage failure: the primary FAT sector write succeeds, the secondary FAT write fails, and the best-effort rollback of the primary sector also fails. The test remounts the resulting medium and verifies:

- The primary FAT still marks the cluster allocated.
- The mirror audit reports the divergent FAT sector.
- A subsequent allocation consults the primary FAT and does not reuse the cluster that remains allocated there.

This is a deterministic reported-I/O-failure test. It does not prove recovery from sudden power loss, torn sectors, or devices that acknowledge writes they have not persisted. FAT32 remains non-journaled; mirror divergence is reported, not automatically repaired.

## Volatile writes and flush barrier

The block-device test double stages writes in a volatile queue, exposes only durable sectors in its crash image, and deliberately commits independent queued writes in reverse order when a flush barrier succeeds. The tests verify that:

- Writes not covered by a successful barrier are absent from the durable crash image.
- A successful `FlushableBlockDevice::flush_barrier` makes all prior queued writes durable despite the simulated reordering.
- A failed barrier does not claim queued writes are durable.

The test is about the trait contract, not the filesystem's transaction protocol. It does not model a physical controller, torn sectors, cache firmware, or power behavior.

## Production boundary

`BlockDevice::flush` defaults to `Unsupported`. The stronger `FlushableBlockDevice` marker is opt-in and its implementers must guarantee that successful barriers cover all earlier writes in their persistence domain. The current VirtIO-MMIO adapter does not implement that marker; this qualification does not change that fact or claim that the current target has a verified durable flush implementation.

The redo journal remains a separate storage primitive and is not integrated into FAT32 or NebulaFS. No journal, crash-consistency, or power-loss-atomicity claim is introduced by these tests.
