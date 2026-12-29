> **Historical K5 milestone snapshot:** This document records the original block-device-only K5 capability integration. Later K7 work adds capability syscalls and extends process-owned policy to file, IPC and selected VirtIO devices. See K7-SECURITY-AND-ISOLATION.md, PROCESS-ABI.md and the current K8 qualification report.

# K5 — Process Capability Enforcement

## Scope

K5 turns the existing generational handle table from an isolated primitive into an enforced kernel authorization boundary for the VirtIO block device. The syscall ABI remains v1; this milestone does not publish new user-visible handle syscalls.

## Capability model

- A grant is bound to a generation-tagged process ID, a kernel object identity, an object type and a rights bitmask.
- Rights are explicit and non-empty. Unknown rights, kernel/zero owners and invalid transfer endpoints are rejected.
- Object authorization succeeds only when the calling process owns a matching grant containing every requested right.
- Rights are attenuated on transfer; the recipient cannot receive rights absent from the source grant.
- Per-object revocation invalidates the old generational handle. Process-wide revocation removes every grant owned by a process.
- A child receives no implicit device authority from its parent. Kernel policy must explicitly grant any additional object access.

## Kernel integration

- The embedded init process receives the initial read/write grant for the VirtIO block device.
- `SYS_BLOCK_READ_SECTOR` requires `RIGHT_READ` for that device before buffer validation or device access.
- `SYS_BLOCK_WRITE_SECTOR` requires `RIGHT_WRITE` before user-memory copying or device access.
- Other user processes are denied these operations unless the kernel explicitly grants the corresponding capability.
- User-process normal exit and user fault revoke all owned handles immediately. Reap and failed-spawn rollback remain idempotent cleanup backstops.
- Capability accounting continues to feed the process registry's owned-handle count.

## Validation

Host tests cover owner checks, missing rights, object-type mismatch, invalid rights masks, per-object revocation and stale-generation rejection. Both AArch64 and ARMv7-A builds/QEMU boots must also verify that the embedded init block read/write path remains operational.

## Deliberate limits

- The handle table is bounded and kernel-owned.
- No userspace handle-transfer or handle-creation syscall is added in K5; userland cannot manufacture device authority.
- Device grants are not inherited automatically.
- This is a single-CPU policy boundary; SMP remains disabled.
- The block device is the first enforced object. Other device, filesystem, network and service objects require their own explicit grant points before they are exposed.

**Status:** K5 implementation branch; acceptance is pending CI and QEMU qualification.
