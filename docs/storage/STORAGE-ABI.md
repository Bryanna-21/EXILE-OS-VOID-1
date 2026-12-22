# Storage ABI and Kernel Integration Requirements

## Existing syscall ABI

The Rust kernel in src/kernel.rs currently defines:

| Number | Name | Implemented behavior |
|---:|---|---|
| 1 | SYS_YIELD | Cooperative yield |
| 2 | SYS_SLEEP | Sleep for kernel ticks |
| 3 | SYS_EXIT | Exit current task |
| 4 | SYS_TICKS | Read scheduler ticks |
| 5 | SYS_WRITE | Bounded UART text output |

There are no storage or filesystem syscall numbers in the kernel or Zig ABI. No Zig storage code may invent syscall numbers or claim that file operations are available to userspace.

## Required kernel-side work before user integration

A coordinated kernel track must design and implement, with architecture-specific trap-frame support and tests:

1. Device discovery and driver ownership, including FDT parsing of storage controller nodes and their address, interrupt, and DMA resources.
2. A real block-device driver for a selected supported controller/platform, with safe MMIO mapping, interrupt handling, DMA/cache rules, and device teardown.
3. Kernel-owned block-device/resource handles and capability checks.
4. A safe syscall boundary for storage service requests. Requests must use validated user buffers or explicit shared-memory handles, bounded lengths, and checked sector ranges.
5. File/directory handle syscalls and process-local handle tables before ordinary applications can use VFS operations.
6. A process loader and service IPC/lifecycle interfaces, which are also prerequisites for independently supervised storage services.

The current page mappings expose only each task's own small user stack and shared user text; there is no general user heap or mapping syscall. The current SYS_WRITE pointer validation is specific to UART output and must not be reused as a storage interface.

## Zig boundary

zig/storage/block.zig defines a backend contract for in-process driver adapters and host fixtures. It is not itself a kernel ABI. The VFS registry resolves paths to filesystem IDs but does not create kernel handles. Until the kernel work above lands, no ls, cat, write, mkdir, or mount utility can truthfully be presented as an operational userspace program.
