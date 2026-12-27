# Filesystem Formats and Persistent Data

## NebulaFS v1

NebulaFS v1 is the native, bounded filesystem used by early userspace. It is mounted through the shared VFS and supports a fixed root directory, bounded file data, create/read/write/seek, and directory iteration. It remains the default test format and is never formatted automatically during boot.

## FAT32 interoperability (K6.5–K6.6)

The shared VFS mount path detects and mounts either NebulaFS v1 or FAT32 without writing to the medium. FAT32 discovery accepts an MBR partition of type 0x0B/0x0C or a FAT32 superfloppy BPB. Mount validation checks the BPB geometry, FAT capacity, data-region bounds, root cluster, partition extent, and FAT32 minimum cluster count before following on-disk references.

K6.5 provides root-directory lookup and iteration, 8.3 short names, file reads, and bounded in-place writes. K6.6 extends this with:

- Traversal through existing nested directories using absolute paths and 8.3 components.
- Creation of regular files in the root or an existing directory through VFS `O_CREAT`.
- Allocation of free data clusters and extension of existing file chains as writes grow a file.
- Mirrored updates to every FAT copy declared by the BPB.
- Directory-chain extension when a directory has no free entry slots.
- Zero-initialization of newly allocated clusters before they are linked into a live chain.
- File truncation with cluster-chain release after the directory entry is detached.
- Host persistence tests covering remount, nested lookup, multi-cluster growth, directory extension, truncation, and mirrored FAT updates.
- QEMU file-syscall round trips on both AArch64 and ARMv7-A using a generated FAT32 volume.

The supported namespace is deliberately bounded but includes the K6 extensions documented below:

- VFAT long names are supported through a bounded codec and directory integration; the VFS name buffer and two-record LFN limit cap accepted names. Short-name aliases are collision checked.
- Nested directory traversal, directory creation/removal, regular-file unlink, same-directory rename, regular-file cross-directory moves, and supported file operations are implemented. Cross-parent directory moves remain unsupported.
- Sparse-file semantics are not implemented; VFS seeks remain bounded to the current file size.
- File writes are synchronous sector read-modify-write operations. There is no journal, copy-on-write metadata transaction, or crash-atomic guarantee across FAT copies and directory entries.
- Mirrored-FAT mode is required; volumes selecting a single active FAT are rejected. The first FAT copy is authoritative for allocation decisions. Allocation/link updates write the primary copy first; frees update secondary copies first and the primary last, preferring a leak over accidental reuse after a partial write failure. Divergent copies are reported by an explicit read-only inspection; an explicit primary-to-secondary repair primitive exists, but mount never repairs mirrors.
- FSInfo free-count and next-free hints are advisory and maintained best-effort; the FAT remains authoritative.
- Device flush capability depends on the underlying block driver; the current VirtIO transport reports flush as unsupported.

The explicit partition API in `src/partition.rs` discovers validated MBR/EBR or GPT partitions and can wrap an extent in a bounded `PartitionDevice`. GPT discovery requires consistent primary and backup metadata and rejects hybrid MBR layouts. Discovery does not automatically select or mount a partition, and it does not change the existing boot path.

Unsupported operations return an error rather than silently changing filesystem structure. A blank, unrecognized, or malformed medium is left unchanged. FAT32 support does not replace or reformat NebulaFS volumes.

## Configuration journal format

zig/storage/config_store.zig implements a small purpose-specific two-slot journal, not a general filesystem.

Each slot occupies exactly one device sector:
- 4-byte little-endian magic (NCFG).
- 4-byte wrapping generation counter.
- 4-byte payload length.
- 4-byte CRC32 of payload.
- Payload bytes, followed by zero padding.

Writes target the inactive slot. Reads validate magic, bounds, and CRC, then choose the newest valid generation using serial-number arithmetic. If the newest slot is corrupt, the prior valid generation remains eligible.

The journal requires a sector size greater than 16 bytes and two consecutive sectors. Its atomic-update guarantee depends on the backend providing atomic single-sector writes; this is not established for physical hardware. A caller supplies a sector-sized scratch buffer and an output buffer, so the code does not allocate memory implicitly.

## Limitations

- FAT32 is not yet a complete general-purpose filesystem: cross-directory directory moves, journaling, and crash-atomic metadata updates remain deferred. Regular-file moves between directories and bounded VFAT long names are supported.
- Neither filesystem provides encryption, wear leveling, or bad-block management.
- A memory fixture proves algorithmic behavior only; it is not physical-device persistence verification.


### K6.7 FAT32 namespace operations

K6.7 adds short 8.3-name directory creation, empty-directory removal, regular-file unlink,
and same-directory rename. Removal detaches the directory entry before reclaiming its FAT
chain; a metadata write failure can therefore leak allocated clusters rather than leave a
live directory entry referencing freed clusters. Full chain validation is performed before
freeing. Cross-directory moves, VFAT long-name records, journaling, and crash-atomic
multi-sector updates remain unsupported. These operations do not alter the default boot
path or automatically format media.


### K6.8–K6.11 VFAT namespace updates

K6.8 introduced a bounded, allocation-free VFAT record codec. K6.9 integrated
validated long-name decoding into path lookup and directory iteration. K6.10
integrated long-name creation and collision-checked 8.3 aliases. K6.11 adds
VFAT-aware rename and regular-file moves between directories: it writes the
destination name and directory entry before retiring the old LFN/short-entry
sequence, preserving the data cluster chain. The operation is not a journaled
transaction; a failure during old-entry cleanup can leave two directory links
to the same file. Cross-directory directory moves remain unsupported because
they require coordinated `..` updates and cycle checks. Same-directory
directory rename is supported.


### K6.12 mirrored FAT write-error rollback

Mirrored FAT entry updates retain the existing safe write ordering: allocation and
link operations update the primary FAT first, while frees update secondary copies
before the primary. If a later copy write reports an I/O error, the implementation
now attempts to restore every earlier sector written by that same operation, in
reverse order, preserving the complete original sector contents and reserved high
nibbles. A fault-injection host test fails the second mirror write and verifies
that the first copy is restored.

This is best-effort rollback for a reported runtime I/O error only. If restoration
also fails, or power is lost between sector writes, FAT copies can still diverge.
There is no journal, durable ordering guarantee, or crash-atomic transaction; the
underlying block device's flush support remains unchanged.


### K6.13 FAT32 FSInfo maintenance

The BPB FSInfo sector pointer is validated against the reserved region. A missing
pointer or invalid FSInfo signatures disables the advisory feature without
blocking an otherwise valid FAT32 mount. Valid free-cluster and next-free values
seed the allocator's scan hint; allocation still checks the FAT entry before
claiming any cluster.

Successful cluster allocation decrements a known free count and advances the
next-free hint. Successful full-chain release increments a known count and
points the next-free hint at the released chain. The FSInfo sector is updated
with read-modify-write while preserving unrelated bytes. If an FSInfo update
fails, the FAT mutation remains successful and the in-memory count becomes
unknown. FSInfo is advisory only: no FAT scan or mirror-repair operation is
performed, and stale hints never override FAT contents.



### K6.14 FAT32 directory-entry write resilience

Directory-entry updates now use bounded sector read-modify-write transactions for
up to three records, matching the filesystem's two-record VFAT long-name limit
plus its short entry. All affected sectors are read and staged before writes;
multiple records in one sector are coalesced into one sector write. If a sector
write reports an error, the implementation attempts to restore the failed sector
and every earlier sector touched by that batch in reverse order.

VFAT name publication now stages its LFN records and short entry as one batch,
rather than exposing a partial sequence when a later sector write fails.
Rename cleanup similarly retires the old LFN sequence and short entry in one
bounded batch after the destination name has been published. Single-entry
metadata writes use the same rollback path.

Rollback is best-effort. A device may fail during restoration, and power loss
can still interrupt a multi-sector operation. This is not journaling, durable
ordering, or crash atomicity; a failed rollback can leave directory metadata
inconsistent. The block-device flush limitation is unchanged.


### K6.15 — interruption and recovery qualification

K6.15 adds a power-loss fault device that stops accepting every write after a
configured number of successful writes, including attempted rollback writes.
The FAT-mirror interruption test demonstrates a real limitation: if power is
lost after the primary FAT sector is written but before the secondary copy,
the copies can diverge. A subsequent mount currently reads the primary FAT and
does not reconcile or repair the secondary copy. This is a test-backed
limitation, not a recovery feature. Applications must not treat a successful
remount as proof that all metadata copies are consistent.

The test models sector writes and abrupt loss at the block-device boundary; it
does not model controller caches, torn physical-sector writes, flush ordering,
or phone storage hardware. FAT32 still has no journal, transaction log, or
power-loss atomicity guarantee. The existing best-effort rollback only applies
when the device remains writable after reporting an error.


### K6.16 — FAT mirror consistency inspection and explicit repair

K6.16 adds an allocation-free, read-only scan of both mirrored FAT copies. The report includes the number of sectors compared, the number of differing sectors, and the first differing sector index. The scan compares complete sectors and never changes the medium. Single-FAT volumes return `Unsupported` for mirror operations.

An explicit primary-to-secondary repair method is available to a caller that has reviewed the inspection result and deliberately chosen the primary copy as the source. It performs a full read-only comparison before writing, then rereads and copies only differing sectors. Later reads or writes can still fail after earlier sectors have been copied. Mount never invokes inspection or repair and never silently reconciles mirrors. This operation is destructive to secondary-only information and is not atomic: write failure or power loss can leave a partially repaired mirror. The method does not establish that the primary FAT is semantically correct, does not journal changes, and does not provide a durability guarantee. A successful return reports sectors examined and sectors written; callers should run inspection again to verify equality.


### K6.17 — read-only primary FAT table audit

K6.17 adds a bounded-memory scan of every data-cluster entry in the primary FAT.
The report classifies entries as free, valid next-cluster links, end-of-chain,
bad-cluster markers, reserved values, or invalid out-of-range values. It also
reports the first cluster with an invalid value. The scan reads one FAT sector
at a time and does not modify the volume.

This is an entry-level audit, not a complete filesystem checker. It does not
walk directory trees, detect cycles or cross-linked chains, identify orphaned
allocated clusters, reconcile mirrored FAT copies, or prove that either FAT is
the correct source of truth. Run mirror inspection separately. No automatic
repair is performed.


### K6.18 — read-only FAT32 chain audit

K6.18 adds a caller-invoked audit for one allocated cluster chain. It validates
the starting cluster, uses Floyd's tortoise-and-hare algorithm to detect cycles
with constant auxiliary memory, then counts clusters for a chain that reaches
an end-of-chain marker. Invalid FAT links and block-device errors are returned
rather than repaired. The audit does not scan directory trees, establish chain
ownership, detect cross-linked files, or identify orphaned allocations. It
does not modify the volume and is not invoked during mount.


### K6.19 — read-only FAT32 directory audit

K6.19 adds a caller-invoked audit for one directory chain. It counts scanned
slots, active entries, deleted entries, VFAT records and volume labels; it also
reports malformed long-name sequences, invalid short-entry attributes or
cluster references, and whether a directory end marker was found. The scan
uses one sector buffer and bounded VFAT scratch space. It does not recurse,
prove global cluster ownership, or repair records. Mount does not invoke it.


### K6.20 — read-only FSInfo consistency audit

K6.20 adds a caller-invoked audit that compares FAT32's advisory FSInfo free
cluster count and next-free hint with the authoritative primary FAT. It reports
whether the FSInfo sector exists, whether all three signatures are valid, the
recorded free count when known, the actual free-cluster count, whether those
counts agree, and whether the suggested next-free cluster is genuinely free.
Unknown, out-of-range, absent, or malformed hints are reported as unknown
rather than trusted. The scan is read-only and does not update FSInfo, alter
allocation hints, repair the FAT, or run during mount. The result validates
only these FSInfo hints; it is not a full filesystem integrity check.


### K6.21 file-chain size audit

K6.21 adds a caller-invoked, read-only check that compares a file's logical byte length with the number of clusters in its allocation chain. It reports required and allocated cluster counts, identifies cyclic chains, and flags a chain that terminates before it can hold the declared file size. Empty files with no first cluster are accepted. Extra allocated clusters are not classified as corruption. This is a per-file primitive; it does not walk directories or prove global cluster ownership.


### K6.22 — read-only directory file-chain audit

K6.22 adds a caller-invoked audit for regular files directly contained in one directory. It checks each file's allocation chain against its declared size, counts empty files, reports chains that are too short or cyclic, and counts malformed first-cluster references. Invalid FAT links and device I/O errors propagate. The pass does not recurse into child directories, detect cross-links, or establish global cluster ownership; it performs no writes and is not run during mount.


### K6.23 — bounded read-only FAT32 directory-tree audit

K6.23 adds an iterative directory-tree audit that starts at a caller-selected
directory and visits nested directories using a fixed 16-frame traversal stack.
It aggregates regular-file chain-size checks across visited directories,
including empty files, undersized chains, cyclic file chains, malformed file
entries, invalid directory references, and directory references back to an
ancestor. It reports the maximum depth reached and counts child directories
that are not entered because the depth bound has been reached.

The audit performs no writes and is not invoked during mount. Directory-chain
I/O errors and malformed FAT links propagate. The depth limit is deliberate:
directories beyond it are reported as skipped rather than recursed into.
Ancestor-cycle detection does not detect duplicate sibling references,
cross-linked files, or global cluster ownership conflicts. It is not a complete
filesystem checker and does not repair metadata.

### K6.24 — caller-workspace cluster ownership audit

K6.24 adds an explicit, read-only cluster ownership audit starting at a
caller-selected directory. The caller supplies a bitmap sized to at least
ceil(data-cluster-count / 8) bytes; the required prefix is cleared before use.
The audit iteratively walks nested directories with a fixed 16-frame stack,
marks every cluster in reachable directory and file chains, and compares the
result with the primary FAT. It reports marked clusters, repeated cluster
references, scanned files/directories, and directories skipped at the depth
limit.

An orphan count is returned only for a scan beginning at the volume root and
only when traversal is complete: no repeated cluster references, malformed
file/directory entries, invalid FAT values, or depth truncation were observed.
Auditing a subtree can still report ownership and repeated references, but its
orphan total remains unknown because allocations elsewhere in the volume may
be legitimate. Otherwise the orphan count is unknown, not
zero. This avoids presenting unvisited or ambiguously owned clusters as
definitive orphans. Invalid links and device I/O errors propagate. The audit
does not modify media and is never invoked during mount.

This remains a bounded subtree audit, not a fully general filesystem checker.
It does not prove ownership outside the selected subtree, does not repair
cross-links or orphaned clusters, and does not provide journal or crash-recovery
semantics. Callers must size and retain the workspace explicitly.




### K6.25 — unified read-only FAT32 volume audit

K6.25 adds an explicit `audit_volume` operation that runs the existing
primary-FAT table audit, mirrored-FAT comparison when a secondary FAT exists,
FSInfo consistency audit, directory-tree audit, and root cluster-ownership
audit. The caller provides the bitmap workspace required by K6.24. Results are
returned as separate component reports in one aggregate structure; no
single health boolean hides which subsystem reported a problem.

This is an orchestration API, not a new repair path. It deliberately performs
multiple independent scans and may therefore be more expensive than invoking
only the specific check a caller needs. It is never run during mount or normal
file operations, performs no writes, and does not repair mirror divergence,
FSInfo hints, directory metadata, cross-links, or orphaned allocations.
A successful audit means only that the included checks completed and reported
their findings; it is not proof of hardware reliability or crash consistency.


### K6.26 — child-directory parent-link audit

K6.26 extends the bounded, read-only directory-tree audit to validate the
mandatory FAT32 "." and ".." records in each visited child directory. The
self-reference must identify the directory's own first cluster, and the parent
reference must identify the cluster of the directory that contains its entry.
The root directory is exempt because it has no parent-entry pair. The audit
reports invalid self and parent links separately, performs no writes, and does
not repair entries. It checks the first sector of each child directory only;
it does not validate unrelated directory metadata or establish crash recovery.


### K6.27 — strict FAT32 dot-entry metadata audit

K6.27 tightens the existing read-only child-directory link audit. The mandatory
`.` and `..` entries must use the directory attribute exactly (not additional
read-only, hidden, system, or archive flags), identify the expected cluster,
and declare a zero file size. Non-canonical attribute combinations and
nonzero sizes are reported through the existing invalid-dot and invalid-dotdot
counters. The audit remains explicit, read-only, bounded to the first sector
of each child directory, and does not repair metadata.


### K6.28 — directory size-field audit

K6.28 extends the read-only FAT32 directory audits to require directory
entries to declare a zero file-size field. The single-directory audit reports
a nonzero directory size as an invalid entry; the tree audit reports it as an
invalid directory entry and does not descend through that entry. The cluster
ownership audit marks the scan incomplete and therefore withholds a definitive
orphan count when it encounters the same inconsistency.

The check does not alter mounting, normal lookup, or file operations. It
performs no writes or repairs and remains part of explicit audit calls only.


### K6.29 — FAT32 volume-label directory audit

K6.29 validates volume-label directory records during the explicit,
read-only directory audit. A volume-label record is accepted only in the
volume root, with the exact volume-label attribute and zero first-cluster and
file-size fields. Additional or duplicate volume-label records are reported as
invalid entries. An unfinished VFAT long-name sequence immediately preceding
a volume-label record is reported as malformed rather than silently discarded.

The audit continues to count volume-label records separately from ordinary
active entries. It does not change mount behavior, perform repairs, or write
to the volume.



### K6.30 — FAT32 boot-sector and backup-BPB audit

K6.30 adds an explicit, read-only audit of the primary FAT32 boot record and
its optional backup boot sector. It reports the primary boot signature and
jump-instruction shape, checks that the BPB hidden-sector count matches the
mounted volume offset, and validates a declared backup sector only when it
falls inside the reserved region.

When a backup sector is in range, the audit checks its boot signature and
compares the BPB/extended-BPB byte range (offsets 11 through 89) with the
primary copy. Boot-code bytes are intentionally excluded from the comparison.
A declared backup sector outside the reserved region is reported as invalid
and is not read. Device read errors propagate. The audit performs no writes
and is not part of mount or normal file operations.



### K6.31 — FAT32 backup FSInfo audit

K6.31 extends the explicit read-only FSInfo audit to inspect the backup FSInfo
sector associated with the BPB backup boot-sector location. The candidate
backup FSInfo sector is the backup boot-sector index plus the primary FSInfo
sector index. It is read only when the resulting sector lies inside the
reserved-sector region.

For an in-range backup copy, the audit validates the three FSInfo signatures
and compares the free-cluster and next-free hint fields with the primary
FSInfo sector. Signature validity and each hint comparison are reported
separately. An invalid signature makes the hint comparisons unknown; an
out-of-range or absent backup location is reported without reading it.

The primary FAT remains authoritative: K6.31 does not use backup hints for
allocation, mount, or repair. The audit performs no writes and device read
errors propagate.


### K6.32 — FAT32 backup boot-sector validation

K6.32 extends the explicit, read-only boot-sector audit to validate the
backup boot sector's jump-instruction shape and hidden-sector count separately
from its signature and BPB comparison. These checks make backup-specific
boot-record defects directly visible rather than relying only on the aggregate
BPB mismatch result. If the declared backup sector is absent or outside the
reserved region, all backup validation fields remain unknown and the sector
is not read. The audit performs no writes and remains outside mount and normal
file operations.


### K6.33 — primary FAT32 BPB geometry audit

K6.33 extends the explicit, read-only boot-sector audit with independent
comparisons between the current primary BPB and the geometry captured when the
volume was mounted. It reports sector size, cluster size, reserved-sector
count, FAT count and size, total-sector count, root cluster, FSInfo and backup
sector pointers, and the derived data-region layout. It also reports whether
the FAT32 legacy fields remain in their supported form.

This is useful for detecting on-media BPB changes after mount and for exposing
which geometry field differs. The audit does not remount the volume or change
cached geometry, allocation, or file operations. It performs no writes; device
read errors propagate.


### K6.34 — read-only MBR partition-table audit

K6.34 adds an explicit audit of the MBR partition table associated with a
mounted FAT32 partition. It reports MBR signature validity, non-empty primary
entries, invalid boot indicators, invalid or out-of-device extents, overlapping
partition pairs, and whether exactly one FAT32 entry still matches the mounted
volume's start and length. The matching entry's slot and partition type are
also exposed.

FAT32 superfloppies are reported as not partitioned; their sector zero is the
volume boot record and is not interpreted as an MBR. For partitioned volumes,
the audit rereads sector zero but does not remount, change cached geometry,
write to the device, or repair partition metadata. Device read errors propagate.


### K6.35 — bounded MBR extended-partition audit

K6.35 extends the explicit read-only partition-table audit to walk MBR
extended-partition chains. It validates each EBR signature, the logical
partition extent relative to its EBR, and the next-EBR link relative to the
extended-partition base. The report counts extended containers, valid logical
partitions, invalid EBR sectors, detected chain loops, bounded-chain
truncations, and overlaps between logical partition extents.

Traversal uses fixed-size stack storage and a maximum of 16 EBR sectors per
extended container. Every EBR and logical extent must remain inside its
containing extended partition and the block device. The audit does not parse
GPT, mount logical partitions, change mount selection, or modify media.


### K6.36 — bounded read-only GPT partition audit

K6.36 adds a standalone GPT metadata audit. It validates the primary header signature, supported header size and CRC, current/backup LBA relationships, usable-LBA bounds, disk GUID presence, and bounded partition-entry-array geometry and CRC. It scans at most 128 entries, validates used partition extents against the usable range, and reports overlapping extents. When the backup header is addressable, its signature, header CRC, reciprocal LBAs, disk GUID, usable range, and entry-array checksum declaration are compared with the primary header. The audit is explicit, performs no writes, does not select or mount partitions, and does not replace MBR/EBR inspection.


K6.37 extends the explicit GPT audit to validate the backup partition-entry array. It checks that the backup header declares the same entry count and size as the primary header, that the array is bounded after the usable-LBA range and before the backup header, and that its CRC matches the backup header. It also compares the bounded backup array bytes with the primary array and reports content divergence separately. The audit remains read-only and does not repair GPT metadata or select/mount partitions.


### K6.38 — GPT partition-entry identity and metadata audit

K6.38 extends the explicit GPT audit beyond partition extents and overlap checks. For each used entry, it reports a zero type GUID, a zero unique partition GUID, a repeated unique GUID, reserved attribute bits (bits 3–47), and malformed UTF-16 partition-name data. Name validation checks surrogate pairing and requires any terminator to be followed only by zero code units. Findings are reported independently from extent validity. The scan remains bounded to the existing 128-entry limit and is read-only; it does not repair entries, select partitions, or mount filesystems.


### K6.39 — GPT header revision and reserved-field audit

K6.39 adds independent primary- and backup-header checks for the supported GPT 1.0 revision value and the required zero reserved 32-bit field. A header can therefore have a valid CRC while still being reported as using an unsupported revision or a nonzero reserved field. When the backup header is unavailable, its new fields remain unknown. The audit remains bounded and read-only; it does not rewrite headers, choose a partition table copy, or mount partitions.


### K6.40 — GPT protective MBR validation

K6.40 adds a read-only check of the protective MBR at LBA 0. It reports the 0x55AA signature, the number of 0xEE protective entries, whether exactly one has a zero boot indicator, starts at LBA 1, and spans the device-bounded protective extent, and how many additional non-empty entries form a hybrid MBR. This is independent of the FAT32 mounted-partition MBR/EBR audit. It does not validate legacy CHS geometry, choose a partition table, write repairs, or mount partitions.


### K6.41 — GPT metadata layout placement audit

K6.41 extends the read-only GPT audit to report whether the primary partition-entry array ends before the first usable LBA, whether the backup header occupies the device's final LBA, and whether the backup partition-entry array ends immediately before that header. These placement checks are separate from basic array bounds and CRC checks, so a readable and checksummed array can still be reported as occupying a structurally invalid region. When no backup header can be addressed, backup placement fields remain unknown. The audit performs no writes, repairs, partition selection, or mounting.
