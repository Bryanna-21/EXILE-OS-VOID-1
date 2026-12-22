# Zig OS implementation roadmap

This roadmap is gated by actual kernel capabilities and executable validation.
A source directory or successful cross-link alone is not evidence that a
service runs on the device.

| Milestone | Scope | Gate / dependency |
|---|---|---|
| U1 | Zig userspace startup, syscall wrappers, bounded runtime arena, cross-architecture ELF build | Existing SVC ABI; ELF remains unloadable until kernel loader exists |
| U2 | Init and service management | Service orchestration core is implemented; process launch, wait/status, IPC and isolation require kernel support |
| U3 | VFS, file descriptors, storage | Kernel VFS/block interfaces and real device discovery |
| U4 | Device services and diagnostics | Device-tree handoff to userspace and driver ownership contract |
| U5 | Framebuffer, renderer, compositor | Framebuffer/display driver and mapping API |
| U6 | Input events and touch abstraction | Interrupt dispatch and input-device drivers |
| U7 | Network interfaces, TCP/IP, DNS, sockets | DMA/network drivers and socket or packet interface |
| U8 | Executable loader, application lifecycle and permissions | ELF loader, address spaces, capabilities and process creation |
| U9 | Terminal, settings, file manager, monitor, launcher | Stable runtime, filesystem, graphics, input and service APIs |
| U10 | Integrated system image and end-to-end validation | All prior gates; QEMU and hardware-specific evidence kept distinct |

## U1 status

Merged U1 mirrors the existing kernel syscall ABI without inventing calls;
Zig SVC wrappers target AArch64 and ARMv7-A; the runtime has a bounded arena
over caller-owned memory; and a minimal freestanding ELF can be cross-linked.
Host tests cover ABI constants and arena behavior.

The current kernel cannot load that ELF or create a user process. U1 validates
the user binary and ABI boundary but does not claim runtime execution.

## U2 status

The U2 service-orchestration core is implemented in
zig/user/service_manager.zig. It provides bounded service registration,
dependency ordering, lifecycle transitions and restart policy decisions,
with host-side tests.

U2 is not complete: the kernel does not yet expose userspace process creation,
executable loading, wait/status retrieval or IPC. The service manager therefore
does not claim to launch or supervise independent processes. Those operations
must be integrated only after the kernel ABI and backing implementations exist.
