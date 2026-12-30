# K5 — Syscall ABI and Kernel Services

## Existing ABI surface

The kernel exposes ABI version 1 and fixed syscall numbers for yield, sleep, exit, ticks, UART write, process spawn/wait, bounded IPC, PID query, bounded user mapping, block sector read/write and file open/read/write/seek/close/directory-read (syscalls 16–21). Additive ABI v1 operations include capability enumeration/inspection/close/transfer (22–25), DHCP/network lease query (26), input event read (27), Ethernet frame send/receive (28/29), full-width parent-PID query (30), GPU compositor frame submission (31), typed device-capability class query (32), owner-local capability duplication (33) and direct-child termination (34). Architecture-specific entry paths use the established AArch64 SVC and ARMv7 SVC conventions.

Syscall 6 retains the trusted kernel-resident user-text path for built-in selftests; other supported entries must resolve inside an executable segment of the embedded init ELF before the kernel loads a private child image. Parent/child wait and receive block and resume through the saved architecture trap frame by default. SYS_WAIT_NONBLOCK (35) and SYS_RECV_NONBLOCK (36) are separate nonblocking polling operations. The original SYS_WAIT (7) and SYS_RECV (9) retain their original blocking behavior and argument semantics. IPC remains bounded and restricted to related processes.

## User-memory enforcement

Syscall buffers pass range checks and per-page translation permission checks. The kernel performs bounded copy-in/copy-out through kernel-owned buffers for UART writes, block-sector operations, IPC messages, file I/O, input events, network frames and GPU compositor rows. AArch64 and ARMv7-A have narrowly scoped user-copy fault fixups: recovery is accepted only from the dedicated copy routine and for the expected fault address. This is not a general exception-table mechanism for arbitrary kernel accesses.

## Capability enforcement

The kernel handle table supports owner checks, rights attenuation, typed objects, generation checks and revocation. Process-owned file and IPC channel endpoints, block-device grants, network read/write grants, input read grants and GPU write grants are checked before their corresponding operations. Device authority is not implicitly inherited by child processes; kernel-created parent/child IPC endpoints follow the explicit relationship policy.

The kernel exposes a bounded capability syscall family for enumeration, inspection, close/revoke, public device-class query, owner-local duplicate and restricted parent/child rights-attenuating transfer. Initial device grants carry TRANSFER only so the designated init supervisor can duplicate and delegate a subset to its own direct children. File and IPC grants remain nontransferable. SYS_TERMINATE_CHILD (34) permits a parent to stop only its own live direct child; it is not a general process-kill API. Arbitrary userspace object creation/grant and unrestricted service-channel creation remain unsupported.

## Limitations

- ABI v1 is a narrow service surface, not a complete process/thread/time/memory/device API.
- Userspace cannot mint arbitrary handles or create unrestricted channels; grants remain kernel-controlled.
- IPC has bounded queues and parent/child endpoints; cancellation and broader message-passing policy remain incomplete.
- Nonblocking wait/receive are separate polling syscalls; they do not provide event multiplexing or a general asynchronous I/O reactor.
- The network lease query returns a fixed-layout structure; broader ABI structure-size negotiation and comprehensive conformance coverage remain outstanding.

## Validation

Host tests, formatting, Clippy, both architecture builds, Zig userspace checks, QEMU filesystem reboot sequences and the QEMU acceptance matrix are tracked in the K8 qualification record. QEMU evidence applies only to the supported virtual platform.

**Status:** ABI v1 and the described bounded process/file/device operations are implemented, but K5 is not complete.
