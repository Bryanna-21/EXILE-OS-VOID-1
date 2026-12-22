# Resource Handles

**Status: bounded kernel-core handle table implemented; live kernel object integration outstanding.**

src/handles.rs provides a fixed-capacity handle table with:
- generation-tagged handles that reject stale references;
- per-entry owner PID, object type, object identifier and rights;
- read, write, transfer and control rights;
- owner and rights checks before authorization;
- transfer restricted to transferable entries and to a rights subset;
- explicit revocation and bulk owner cleanup.

The table stores references to kernel-owned object identifiers; it does not allocate or expose kernel object memory. Object lifetime remains the responsibility of the owning subsystem.

## Outstanding integration
The kernel currently owns one bounded handle table and revokes entries by owner PID during process reap. There are no handle create/close/transfer syscalls or live subsystem-object registration yet. IPC still uses the existing PID-targeted queue authorization. These APIs are kernel-core foundations, not a completed capability ABI.
