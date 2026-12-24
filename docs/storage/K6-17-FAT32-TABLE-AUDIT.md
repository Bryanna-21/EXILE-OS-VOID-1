# K6.17 — FAT32 primary table audit

## Scope

K6.17 adds a read-only, bounded-memory audit of data-cluster entries in the primary FAT. It is intended to provide useful evidence before any manual recovery decision, without changing on-disk state.

## API

- `FatTableAuditReport` reports entries scanned, free clusters, valid next-cluster links, end-of-chain entries, bad-cluster markers, reserved values, invalid values, and the first invalid cluster.
- `Fat32::audit_primary_fat` reads one primary-FAT sector at a time and classifies entries for valid data-cluster indices only.
- No allocation or writes are performed by the audit.

## Classification

- `0`: free cluster.
- A valid data-cluster number: next-cluster link.
- FAT32 end-of-chain range: end-of-chain.
- Bad-cluster marker: bad cluster.
- Reserved marker values: reserved.
- Any other value: invalid; the first corresponding cluster index is reported.

## Limits

This is not a full filesystem checker. It does not traverse directories, verify file sizes against chain lengths, detect cycles or cross-linked chains, identify allocated-but-unreachable clusters, compare secondary FAT copies, or establish which mirror is correct. Mirror inspection remains a separate operation. The audit never repairs or modifies the volume.

The scan validates entry values only and uses the primary FAT because that is the current allocation/read authority in this implementation. Results are evidence for diagnostics, not authorization to overwrite a divergent mirror.

## Tests

- Confirms the fixture baseline: two end-of-chain entries and all remaining data-cluster entries free.
- Injects reserved, bad, and out-of-range values and checks each classification and the first invalid cluster.
- Verifies the scanned FAT sector is unchanged after the audit.
- Host tests model the block-device interface and do not qualify physical storage hardware.
