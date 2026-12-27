# K6.37 — GPT backup entry-array audit

## Scope

K6.37 extends the explicit, bounded GPT audit with validation of the backup partition-entry array. It does not alter block-device initialization, partition selection, filesystem mounting, or normal I/O.

## Report fields

- `backup_entry_array_bounds_valid`: whether the backup header's entry count and size match the primary geometry, the array has a valid bounded size, and the array lies after the usable-LBA range and before the backup header.
- `backup_entry_array_crc_valid`: whether the CRC of the declared backup array matches the backup header's array CRC field.
- `backup_entry_array_matches_primary`: whether each declared byte of the backup array matches the corresponding primary array byte.

When no addressable backup header exists, these fields are `None`. When a backup header exists but its signature, CRC, geometry, or array bounds are invalid, the audit reports false rather than reading an untrusted array.

## Safety and limits

The scan is bounded by the existing 128-entry maximum and uses fixed sector-sized buffers. It compares only the declared array bytes, not padding beyond the declared array length. The audit is read-only: it performs no repairs, writes, partition selection, or mounting. Device read errors propagate.

A matching backup array does not establish that every GPT semantic rule is satisfied, nor does it prove that the primary copy is authoritative. No automatic recovery is attempted.

## Validation

Host tests cover a valid mirrored primary/backup array, backup-array content and CRC corruption, and an array located inside the usable-LBA range. The repository CI workflows remain the acceptance gate for the pull request.
