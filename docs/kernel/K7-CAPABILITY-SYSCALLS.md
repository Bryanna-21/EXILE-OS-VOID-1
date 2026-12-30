# K7 — Process capability syscall interface

## Compatibility

The capability syscalls are additive to the existing two-argument ABI v1.
Existing syscall numbers and file/block/IPC behavior remain unchanged. The
kernel remains the only authority that creates grants; userspace cannot
manufacture a device, file, channel, process, or event capability by choosing
an object identifier.

## Syscalls

| Number | Name | Arguments | Result |
|---:|---|---|---|
| 22 | `SYS_CAP_ENUM` | `cursor, CapabilityInfo*` | Next table cursor, or zero when enumeration is complete |
| 23 | `SYS_CAP_INFO` | `handle, CapabilityInfo*` | Zero after owner-checked inspection |
| 24 | `SYS_CAP_CLOSE` | `handle, 0` | Zero after revocation |
| 25 | `SYS_CAP_TRANSFER` | `handle, CapabilityTransfer*` | New generation-tagged handle owned by the target |
| 32 | `SYS_CAP_DEVICE_CLASS` | `handle, 0` | Public block/network/input/GPU class; kernel object IDs remain hidden |
| 33 | `SYS_CAP_DUPLICATE` | `handle, rights` | New owner-local handle, limited to existing rights |
| 34 | `SYS_TERMINATE_CHILD` | `direct_child_pid, exit_code` | Stops only a live direct child of the caller |
| 35 | `SYS_WAIT_NONBLOCK` | `direct_child_pid, 0` | Exit status, zero while still running |
| 36 | `SYS_RECV_NONBLOCK` | `IpcMessage*` | Message length, zero when queue is empty |

The process supervisor uses the separate nonblocking polling syscalls 35 and 36. Existing blocking `SYS_RECV` (9) and `SYS_WAIT` (7) are unchanged.

Both pointer arguments are copied through the kernel's checked user-copy
routines. Invalid, unmapped, read-only, overflowing, or truncated structures
are rejected. Handles remain opaque generation-tagged values; object IDs are
never returned to userspace.

## Structures

`CapabilityInfo` is 16 bytes:

- `handle: u64`
- `rights: u32`
- `object_type: u32`

Object type values are Channel=1, Event=2, File=3, Device=4, Process=5.
Rights are READ=1, WRITE=2, TRANSFER=4, CONTROL=8.

`CapabilityTransfer` is 16 bytes:

- `target_pid: u64`
- `rights: u32`
- `reserved: u32` (must be zero)

## Authorization rules

- Enumeration returns only entries owned by the calling process.
- Inspection and close require exact handle ownership and generation match.
- Closing a File capability also closes its process-owned VFS descriptor, so a
  revoked capability cannot strand an inaccessible descriptor.
- Transfer requires a live direct parent or child, an existing TRANSFER right,
  and a requested rights mask that is a subset of the source grant. Transfer
  moves the existing table slot and invalidates the sender's old handle.
- Current production block, file, and IPC grants do not include TRANSFER.
  This is deliberate: no device authority or channel endpoint is implicitly
  transferable. Future kernel policy must explicitly mark a grant transferable.

## Validation

Host tests cover owner-scoped lookup/enumeration, stale-generation rejection,
rights attenuation and transfer. The live Zig init regression enumerates and
inspects its device capability, enumerates its file capability, closes that
capability through the generic API, and verifies the VFS descriptor is no
longer usable on both AArch64 and ARMv7-A.

This is a bounded capability-management API, not an arbitrary object creation
or delegation API. Kernel policy remains responsible for object creation,
initial grants, and transfer eligibility.
