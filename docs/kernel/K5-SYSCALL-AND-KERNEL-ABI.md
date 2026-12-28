# K5 — Syscall ABI and Kernel Services

## Existing ABI surface

The kernel exposes ABI version 1 and fixed syscall numbers for yield, sleep, exit, ticks, UART write, process spawn/wait, bounded IPC, PID query, one-page data mapping, block sector read/write, and file open/read/write/seek/close/directory-read (syscalls 16–21). Architecture-specific entry paths use the existing AArch64 SVC and ARMv7 SVC conventions. Zig userspace builds and ABI consistency checks remain part of hosted CI.

Additive syscall 30 returns the caller's full-width generation-tagged parent PID; this is required for ARMv7-A child services because process IDs are 64-bit even when userspace pointers are 32-bit. Syscall 6 retains the trusted kernel-resident user-text path for built-in selftests and otherwise validates the entry against the embedded init ELF before loading a private child image. The receive syscall blocks when the caller's bounded inbox is empty. Parent/child process wait also blocks and resumes through the saved architecture trap frame. IPC remains bounded and restricted to related processes.

## User-memory enforcement

Syscall buffers pass range checks and per-page translation permission checks. The kernel performs bounded copy-in/copy-out through kernel-owned buffers for UART writes, block-sector operations, IPC messages and file I/O. AArch64 and ARMv7-A have narrowly scoped user-copy fault fixups: recovery is accepted only from the dedicated copy routine and for the expected fault address. This is not a general exception-table mechanism for arbitrary kernel accesses.

## Capability enforcement

The K5 block-device policy requires process-owned read/write rights before block syscalls validate buffers or access the device. K7 extends this boundary to non-transferable process-owned file descriptors and parent/child IPC channel endpoints; file and IPC operations check their rights, and grants are revoked on process teardown.

The kernel handle table supports owner checks, rights attenuation, typed objects, generation checks and revocation. These primitives are enforced internally, but userspace does not yet have a complete general-purpose handle/capability syscall family.

## Limitations

- ABI v1 is still a narrow service surface, not the complete process/thread/time/memory/device API.
- Userspace cannot generally create, duplicate, transfer, restrict or revoke arbitrary handles; channel grants are kernel-created under parent/child policy.
- IPC has bounded queues and parent/child endpoints; arbitrary service channels, cancellation and broader message-passing policy remain incomplete.
- The DHCP network-configuration query returns a fixed 24-byte structure to the embedded init process under a read-only network-device capability. A complete stable Zig ABI specification with structure-size negotiation and comprehensive cross-architecture conformance coverage remains outstanding.

## Validation

Host tests, formatting, Clippy, both architecture builds, Zig userspace U1, the QEMU filesystem reboot sequence and the QEMU acceptance matrix are tracked in K8's validation record. QEMU evidence applies only to the supported virtual platform.

**Status:** Partially implemented; ABI v1, blocking parent/child IPC, file syscalls and process-owned resource checks exist, but K5 is not complete.
