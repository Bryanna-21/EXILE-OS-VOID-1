# Zig OS implementation roadmap

This roadmap is gated by actual kernel capabilities and executable validation.
A source directory or successful cross-link alone is not evidence that a
service runs on the device.

| Milestone | Scope | Gate / dependency |
|---|---|---|
| U1 | Zig userspace startup, syscall wrappers, bounded runtime arena, cross-architecture ELF build | Existing SVC ABI; ELF remains unloadable until kernel loader exists |
| U2 | init, process lifecycle, service manager, IPC | Kernel process creation, wait/exit status, IPC and isolation contracts |
| U3 | VFS, file descriptors, storage | Kernel VFS/block interfaces and real device discovery |
| U4 | device services and diagnostics | Device-tree handoff to userspace and driver ownership contract |
| U5 | framebuffer, renderer, compositor | Framebuffer/display driver and mapping API |
| U6 | input events and touch abstraction | Interrupt dispatch and input-device drivers |
| U7 | network interfaces, TCP/IP, DNS, sockets | DMA/network drivers and socket or packet interface |
| U8 | executable loader, application lifecycle and permissions | ELF loader, address spaces, capabilities and process creation |
| U9 | terminal, settings, file manager, monitor, launcher | Stable runtime, filesystem, graphics, input and service APIs |
| U10 | integrated system image and end-to-end validation | All prior gates; QEMU and hardware-specific evidence kept distinct |

## U1 status

Implemented in the U1 branch: the existing kernel syscall ABI is mirrored
without inventing calls; Zig SVC wrappers target AArch64 and ARMv7-A; the
runtime has a bounded arena over caller-owned memory; and a minimal freestanding
ELF can be cross-linked. Host tests cover ABI constants and arena behavior.

The current kernel cannot load that ELF or create a user process. U1 therefore
validates the user binary and ABI boundary but does not claim runtime execution.
