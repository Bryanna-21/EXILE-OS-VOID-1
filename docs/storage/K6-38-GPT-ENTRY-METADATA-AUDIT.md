# K6.38 — GPT partition-entry identity and metadata audit

## Purpose

K6.38 extends the explicit, bounded GPT audit to validate the identity and
metadata fields of used partition entries, not only their extents and overlap.

## Checks

For each used partition entry, the audit independently reports:

- A zero partition type GUID.
- A zero unique partition GUID.
- A duplicate nonzero unique partition GUID.
- Reserved attribute bits set in bits 3–47.
- A malformed UTF-16 partition name, including unpaired surrogates or
  nonzero code units after a null terminator.

These findings do not replace the existing extent and overlap checks.
Unused entries (zero type GUID) remain excluded from the used-entry scan.

## Bounds and safety

The audit retains the existing maximum of 128 entries and fixed-size
entry/sector buffers. It performs no writes, repairs, partition selection,
or filesystem mounting. Device read errors continue to propagate.

A clean report is not a complete GPT conformance certification. It does not
validate every UEFI semantic rule, partition-type-specific attribute meaning,
or filesystem contents.

## Tests

Host regression tests cover the valid baseline, zero type and unique GUIDs,
duplicate unique GUIDs, reserved attribute bits, invalid UTF-16 surrogate
sequences, and preservation of the existing read-only behavior.
