# Process ABI

**ABI status: ABI v1 remains stable and includes additive process, capability and device-service syscalls.**

The syscall numbers and fixed request layouts are defined in src/kernel.rs and mirrored in zig/user/abi.zig. Current ABI v1 surfaces include:
- ABI version, yield/sleep/exit/ticks and bounded UART output.
- Parent/child spawn, blocking wait/reap, nonblocking child-status polling (35), PID and parent-PID queries. SYS_WAIT (7) argument bit 0 selects nonblocking polling; zero preserves blocking wait.
- Bounded parent/child IPC and a bounded user mapping interface. SYS_RECV (9) remains blocking; SYS_RECV_NONBLOCK (36) polls the queue without blocking.
- Process-owned block and file operations, including open/read/write/seek/close/directory enumeration.
- Capability enumeration, inspection, close/revoke and restricted rights-attenuating transfer (syscalls 22–25); public device-class query (32), owner-local duplicate (33) and direct-child termination (34).
- DHCP/network lease query (26), input event read (27), Ethernet frame send/receive (28/29), full-width parent PID query (30) and GPU compositor frame submission (31).

Syscall 6 retains the built-in kernel-resident user-text self-test path. Other supported child entries must resolve inside an executable segment of the embedded init ELF; the kernel loads a private child image and stack. Spawn does not accept an arbitrary usersupplied ELF buffer or install/run arbitrary package payloads.

## Process identity and lifecycle

src/process.rs provides bounded generation-tagged process identities and lifecycle state. PIDs are not scheduler slot numbers. The live kernel path synchronizes process creation, exit, direct-child wait/reap and resource cleanup with scheduler lifecycle. Parent/child IPC endpoints and device/file grants are kernel-created under explicit policy.

The ABI is intentionally narrow. It does not expose arbitrary process creation, arbitrary service-channel creation, unrestricted capability minting or a general-purpose executable loader. The service supervisor uses explicit capability duplication and transfer to delegate only required device rights. SYS_TERMINATE_CHILD is restricted to direct children and always uses the normal wait/reap cleanup path. Any future extension must preserve ABI v1 compatibility and be mirrored/tested on AArch64 and ARMv7-A.
