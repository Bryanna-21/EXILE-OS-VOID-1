# Nebula Mobile kernel storage milestones

## 2026-12-24 — K6.11

Added bounded VFAT-aware rename and regular-file moves between directories.
Destination entries are written before old namespace entries are retired.
Same-parent directory rename is supported; cross-parent directory moves are
rejected pending safe `..` maintenance and cycle detection.

This is an experimental filesystem milestone, not a claim of journaled or
crash-atomic metadata updates. See
[ K6.11 implementation report ](K6-11-VFAT-RENAME-MOVE.md) for scope and limits.


## 2026-12-25 — K6.12

Added best-effort rollback of earlier FAT-copy sector writes when a later mirrored
FAT update reports an I/O error, plus fault-injection coverage that verifies the
primary copy is restored after a secondary-copy failure. This does not provide
crash atomicity, journaling, or a guarantee when rollback itself fails.


## 2026-12-25 — K6.13

Added validated FAT32 FSInfo parsing and best-effort free-count/next-free hint
maintenance. Valid hints guide the allocation scan but never replace checking
the authoritative FAT. Invalid FSInfo signatures disable the feature without
blocking mount; failed FSInfo writes do not fail successful FAT mutations.


## 2026-12-25 — K6.14

Added bounded, allocation-free FAT32 directory-sector write batching with
best-effort rollback on reported I/O errors. VFAT name publication and rename
source retirement now update their bounded LFN/short-entry sequences through
the batch path. Tests cover rollback across sectors and coalescing records in
one sector. This does not provide journaling or crash atomicity.


## 2026-12-25 — K6.15

Added a power-loss test device that permanently rejects writes after a selected
write boundary, including rollback attempts. A test interrupts a mirrored FAT
update between copies, remounts the volume, and verifies that the primary and
secondary FATs remain divergent and are not automatically repaired. This
qualifies the current recovery boundary; it does not add a recovery mechanism,
journal, or crash-atomic guarantee.


## 2026-12-25 — K6.16

Added read-only full-sector comparison of mirrored FAT copies and an explicit, caller-invoked primary-to-secondary repair operation with a read-only preflight. Mount remains non-mutating. Repair is destructive to secondary-only information and can be interrupted; no journaling, semantic validation of the primary copy, or crash-atomic guarantee is claimed.


## 2026-12-25 — K6.17

Added a bounded-memory, read-only scan of the primary FAT's data-cluster
entries. The audit classifies free, linked, end-of-chain, bad, reserved, and
invalid values and reports the first invalid cluster. It performs no writes
and does not claim full chain, directory reachability, cross-link, or mirror
consistency validation.


## 2026-12-25 — K6.18

Added a read-only, constant-memory audit for an individual FAT32 cluster chain.
The audit detects cycles, counts clusters in a chain that reaches end-of-chain,
and propagates invalid-link or device-I/O errors. It does not walk directories
or perform repairs.


## 2026-12-25 — K6.19

Added a read-only audit for one FAT32 directory chain, including directory-slot
counts, VFAT sequence validation, short-entry attribute and cluster-reference
checks, and explicit end-marker reporting. No repair or mount-time scan occurs.


## 2026-12-25 — K6.20

Added a read-only FSInfo consistency audit. It compares valid advisory free
cluster and next-free hints against the primary FAT, reports absent or invalid
FSInfo signatures and stale hints, and performs no repairs or mount-time scan.


## 2026-12-25 — K6.21

Added a read-only per-file allocation-chain audit. It computes the minimum cluster count implied by the logical file size, reports cycles and incomplete chains, and identifies chains too short for their declared contents. No writes, repairs, recursive directory traversal, or global ownership claims are made.


## 2026-12-25 — K6.22

Added a bounded, read-only audit of regular-file allocation chains within one directory. It reports empty files, undersized chains, cycles, and malformed file-entry cluster references without recursion, repair, or global ownership claims.


## 2026-12-25 — K6.23

Added an iterative, read-only FAT32 directory-tree audit with a fixed-depth
traversal stack. It aggregates file-chain validation across nested directories,
reports malformed references and ancestor directory cycles, and explicitly
counts directories skipped at the depth bound. No repair or mount-time scan
is performed; global cross-link and ownership detection remain out of scope.

## 2026-12-25 — K6.24

Added a caller-workspace, read-only FAT32 cluster ownership audit. The caller
supplies a volume-sized bitmap; the audit marks reachable file and directory
chains, counts repeated references, and reports orphaned allocations only
when traversal completeness is established. A fixed traversal-depth limit,
explicit workspace sizing, and unknown orphan totals on incomplete scans avoid
false completeness claims. No media writes, automatic repairs, or mount-time
scans are performed.


## 2026-12-25 — K6.25

Added an explicit read-only FAT32 volume audit that aggregates primary FAT
classification, mirrored-FAT comparison (when a secondary copy exists), FSInfo
hint validation, directory-tree checks, and cluster-ownership/orphan analysis.
The caller supplies the ownership bitmap. The operation is intentionally
separate from mount and normal I/O, performs multiple full scans, and never
repairs metadata. Component reports remain visible so callers can distinguish
mirror divergence, advisory FSInfo problems, malformed directory trees, and
ownership conflicts instead of receiving a misleading single "healthy" flag.


## 2026-12-25 — K6.26

Extended the read-only FAT32 directory-tree audit to check child-directory
"." self references and ".." parent references. The root is exempt; invalid
self and parent links are reported separately. The audit performs no writes or
repairs and checks only the first sector of each child directory.


## 2026-12-25 — K6.27

Tightened the read-only FAT32 child-directory link audit: `.` and `..`
must have exactly the directory attribute, the expected cluster reference,
and a zero file size. Added a no-write regression test for non-canonical
attribute and size metadata. No mount-time audit or repair was introduced.


## 2026-12-25 — K6.28

Extended the read-only FAT32 directory, directory-tree, and cluster-ownership
audits to reject directory entries with nonzero file sizes. The tree audit
does not descend through malformed directory metadata; ownership auditing
marks the scan incomplete and withholds the orphan total. Regression coverage
verifies all three reports and confirms the audit leaves media unchanged.


## 2026-12-26 — K6.29

Hardened the explicit FAT32 directory audit for volume-label records. Labels
are valid only in the root directory, with exactly the volume-label attribute,
zero cluster reference and zero file size; duplicates and malformed records
are counted as invalid entries. Pending VFAT records before a label are now
reported as malformed. Added read-only regression coverage for valid root
labels, malformed and duplicate labels, non-root labels, and interrupted LFN
sequences. No mount-time audit or media repair was introduced.



## 2026-12-26 — K6.30

Added an explicit read-only FAT32 boot-sector audit. It checks the primary
signature and jump form, verifies the BPB hidden-sector count against the
mounted volume offset, and inspects an optional backup boot sector only when
it lies within the reserved region. Backup signature and BPB consistency are
reported independently; boot-code bytes are excluded from the BPB comparison.
No mount-time scan, repair, or media write was introduced.



## 2026-12-26 — K6.31

Extended the explicit read-only FAT32 FSInfo audit to inspect the optional
backup FSInfo copy derived from the backup boot-sector and primary FSInfo
indices. It validates backup signatures and reports free-count and next-free
hint agreement with the primary copy. Out-of-reserved-area locations are not
read; invalid signatures leave comparisons unknown. No mount-time behavior,
allocation policy, or repair path changed.


## 2026-12-26 — K6.32

Extended the explicit read-only FAT32 boot-sector audit with independent
backup jump-instruction and hidden-sector-count validation. Out-of-range
backup sectors remain unread, and no mount-time behavior or media writes
were introduced.


## 2026-12-27 — K6.33

Extended the explicit read-only FAT32 boot-sector audit with field-by-field
primary BPB geometry comparisons against the geometry captured at mount.
Added checks for sector and cluster sizing, reserved sectors, FAT count and
size, total sectors, root cluster, FSInfo/backup pointers, derived data-region
layout, and supported FAT32 legacy fields. Regression tests mutate BPB bytes
after mount to verify stale on-disk geometry is reported without repair or
writes.


## 2026-12-27 — K6.34

Added an explicit, read-only MBR partition-table audit for mounted FAT32
partitions. It validates boot indicators and partition extents, detects
overlapping primary entries, and confirms whether exactly one FAT32 entry
still matches the mounted volume. Superfloppies are identified separately so
their volume boot record is never misinterpreted as an MBR. No mount-time
behavior, cached geometry, partition metadata, or media writes are changed.


## 2026-12-27 — K6.35

Extended the explicit read-only MBR partition audit with bounded EBR-chain
traversal. It validates EBR signatures, logical partition extents, and links
relative to the extended-partition base; reports malformed EBRs, loops,
truncation at the fixed traversal budget, and logical-extent overlaps. Uses
fixed-size storage, performs no writes, and does not alter mount behavior.


## 2026-12-27 — K6.36

Added a bounded, read-only GPT audit covering primary header CRC and geometry, partition-entry-array bounds and CRC, partition extent validity and overlaps, and reciprocal backup-header metadata. Entry scanning is capped at 128 records. No mount selection, partition mounting, repair, or media writes were introduced.


## 2026-12-27 — K6.37

Extended the bounded, read-only GPT audit to inspect the backup partition-entry array. The audit validates backup-array bounds and CRC, verifies entry geometry against the primary header, and compares backup array contents with the primary array. Tests cover a valid mirrored array, corrupted backup content/CRC, and an array placed inside the usable-LBA region. No repair, mount selection, or media writes were introduced.


## 2026-12-27 — K6.38

Extended the bounded, read-only GPT audit to validate used partition-entry metadata: nonzero type and unique GUIDs, duplicate unique GUIDs, reserved attribute bits, and well-formed UTF-16 names. The scan remains capped at 128 entries, uses fixed-size storage, and performs no writes, repairs, partition selection, or mounting.


## 2026-12-27 — K6.39

Extended the read-only GPT audit to validate the primary and backup header revision against the supported GPT 1.0 revision and to report whether each header's reserved 32-bit field is zero. These checks are independent of header CRC validity, so a structurally checksummed but unsupported or malformed header remains visible. No writes, repair, partition selection, or mounting were added.


### K6.40 — protective MBR audit for GPT disks

K6.40 extends the explicit GPT audit to inspect sector zero as a protective MBR. It reports the MBR signature, count of 0xEE entries, whether the single protective entry has a clear boot indicator and the expected LBA-1 start and device-bounded size, and the number of additional non-empty hybrid entries. The check is separate from the FAT32-mounted-volume MBR/EBR audit. It is read-only, does not change partition selection, and does not repair legacy partition metadata.


## 2026-12-27 — K6.41

Extended the explicit GPT audit with primary partition-entry-array placement relative to the usable-LBA range, backup-header placement at the final device LBA, and backup-array adjacency to its header. These checks distinguish bounded/in-range metadata from metadata placed in a structurally invalid region. The audit remains read-only and does not repair, select, or mount partitions.


## 2026-12-27 — Consolidated partition discovery

Added an explicit, bounded MBR/EBR/GPT partition discovery API and partition-relative block-device view. MBR primary entries and bounded EBR chains are checked against device and container bounds; GPT discovery requires the full primary/backup audit, consistent protective MBR, valid entry metadata, and non-overlapping extents. The new view translates relative sector I/O and rejects requests outside the selected partition. Discovery is read-only and does not alter boot-time mount selection.


## 2026-12-27 — K7.1 bounded storage redo journal

Added an explicit, fixed-capacity redo-journal primitive with alternating
checksummed headers, payload preflight, idempotent replay, and recovery after
interrupted target writes. Transactions require a real device flush barrier
and reject journal overlap and duplicate targets. The primitive is not yet
integrated with FAT32, NebulaFS, VFS, or boot; the current VirtIO-MMIO v1
transport reports flush as unsupported, so durable commits fail before
writing on that transport.
