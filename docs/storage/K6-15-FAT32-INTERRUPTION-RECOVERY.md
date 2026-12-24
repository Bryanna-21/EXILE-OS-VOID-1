# K6.15 — FAT32 interruption and recovery qualification

## Scope

K6.15 adds a deterministic block-device power-loss simulator and tests the on-disk
state after writes stop permanently at selected boundaries. Unlike the existing
one-shot I/O fault device, the simulator also rejects rollback writes after the
simulated loss.

## Implemented

- Added `CrashDisk`, which permits a bounded number of successful writes and
  then rejects all later writes.
- Added a mirrored-FAT interruption test. Power loss after the primary FAT copy
  is written but before the secondary copy leaves the copies divergent.
- Remounted the interrupted volume and verified the current implementation
  selects the primary FAT but does not repair the secondary copy.
- Added a directory-batch interruption test. If the first sector write
  completes and power is lost before the next sector, the batch can remain
  partially published because rollback is no longer possible.
- Documented the recovery boundary in the filesystem format guide and changelog.

## Verified conclusions

The tests intentionally demonstrate limitations rather than claiming recovery:
a successful mount does not prove that mirrored FATs or a multi-sector directory
batch are mutually consistent. Current rollback is best-effort only while the
device continues accepting writes.

## Explicit non-goals and limitations

- No journal, redo/undo log, copy-on-write metadata transaction, or repair pass.
- No guarantee against torn physical-sector writes, volatile controller caches,
  reordered writes, or sudden power loss on real storage.
- No physical-device testing; the simulator operates at the BlockDevice sector
  interface.
- No automatic choice or repair of a divergent secondary FAT.
- No change to the default boot path or automatic formatting behavior.

## Validation

The new tests run as part of the existing host test suite. CI results must be
checked against the final branch head before this milestone is considered
qualified or merged.
