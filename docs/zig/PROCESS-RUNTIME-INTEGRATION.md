# Zig Process Runtime Integration

**Status: ABI v1 process/runtime integration is active and boot-qualified in a bounded QEMU supervisor path.**

zig/user/syscall.zig wraps the versioned ABI for process spawn/wait/exit/PID, mmap/munmap, IPC, yield/sleep, UART output, file operations, capability management, input event reads, Ethernet frame send/receive and GPU compositor frame submission. Fixed request layouts and syscall constants are mirrored in zig/user/abi.zig.

## Current integration

- The kernel validates and loads the embedded Zig init ELF into user mode on AArch64 and ARMv7-A.
- The supervisor launches child copies of that validated embedded ELF through the kernel spawn path, exchanges bounded parent/child IPC messages and waits/reaps each worker.
- File descriptors are bounded and process-owned; exit/fault cleanup closes the terminating process's descriptors and revokes its grants.
- Device operations are process-capability checked. Child processes do not implicitly inherit block, network, input or GPU authority.
- The QEMU qualification starts three short-lived workers sequentially to respect the bounded process budget.

## Limits

- The supervisor workers are lifecycle qualification tasks, not persistent production services.
- The current user memory-map syscall remains a bounded mapping interface; it is not a general-purpose unrestricted memory-region API.
- Kernel-controlled object creation/grant remains intentional. Arbitrary userspace capability creation and unrestricted channel creation are not exposed.
- The service manager does not yet have a persistent production manifest, crash-loop supervisor or comprehensive service/device restart policy.

The exact ABI and process behavior must remain compatible on both supported architectures. Use current-head host, quality, Zig userspace and QEMU workflows as the acceptance evidence.
