# K6.11 — VFAT rename and regular-file move implementation

## Scope

This milestone extends the FAT32 namespace implementation already present in
K6.8–K6.10. It does not change the syscall ABI, mount selection, or default boot
path.

## Implemented

- Resolve and validate bounded UTF-8 VFAT destination components.
- Rename files and directories within their current parent directory.
- Move regular files between existing directories.
- Preserve the source short-entry metadata, first cluster, and file size.
- Create a destination LFN sequence and collision-checked 8.3 alias using the
  existing K6.10 directory writer.
- Locate and retire the source LFN records as well as its short entry.
- Reject existing destination names.
- Reject cross-directory directory moves until safe `..` updates and directory
  cycle prevention are implemented.
- Keep the implementation allocation-free and within the existing
  `MAX_NAME`/two-LFN-record bound.

## Failure ordering and guarantees

The destination entry is published before the source entry is retired. If
publishing the destination fails, the source remains intact. If cleanup of the
source fails after destination publication, the operation may leave two names
referencing the same cluster chain. This is preferable to deleting the only
namespace reference before the replacement exists, but it is not a transaction.

There is no journal, copy-on-write metadata protocol, or crash-atomic guarantee.
The current VirtIO block transport does not provide a supported flush operation,
so this milestone does not claim durable completion after power loss.

## Regression coverage added

- Long-name file rename and old-name lookup failure.
- Directory iteration exposes only the new name after successful rename.
- Regular-file move between directories while preserving file contents.
- Existing destination rejection.
- Cross-directory directory-move rejection.

These tests execute against the deterministic in-memory FAT32 fixture. CI must
pass on the exact branch head before merge; QEMU tests remain the existing
architecture boot/syscall suite and do not simulate physical storage failures.

## Deferred

- Cross-directory directory moves and safe `..` rewriting.
- Case-only rename semantics.
- Journaling, rollback after partial metadata I/O, and crash recovery.
- FSInfo updates, FAT mirror repair, sparse files, and broader Unicode
  normalization/case folding.
- Physical-device storage qualification.
