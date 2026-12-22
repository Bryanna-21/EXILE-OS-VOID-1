# U4 — Hardware service architecture

## Implemented foundation

- `zig/hardware/device.zig` defines typed device descriptors, bounded registration/enumeration, MMIO and IRQ conflict checks, and explicit lifecycle transitions.
- `zig/hardware/services.zig` defines fixed-capacity device-bound service registration and explicit dependency-ordered startup transitions.
- `zig/hardware/console.zig` chunks diagnostics to the kernel's 128-byte SYS_WRITE limit and uses the existing UART syscall.
- `zig/hardware/clock.zig` exposes scheduler ticks, sleep and cooperative yield from the U1 runtime.
- Registration accepts descriptors from a platform enumerator; it does not probe hardware or invent devices.

## Platform boundary

The Rust kernel's FDT parser currently extracts RAM, CPU count, PSCI and GICv2 information only. It does not enumerate arbitrary platform nodes. The kernel initializes PL011 UART, GICv2 and the generic timer, but exposes no userspace device/resource handles, MMIO mapping, interrupt subscription or device-control syscalls.

Consequently no Zig userspace code can currently discover or drive physical devices. A future Rust platform-discovery API must export validated descriptors and owned capabilities before a Zig service can claim a device. Serial output remains the existing kernel SYS_WRITE path, not a newly implemented userspace UART driver.

## Resource policy

MMIO ranges are half-open [start,end). Overlap and duplicate IRQ assignment are rejected conservatively. IRQ sharing is not supported by this initial registry. Resource values are metadata only; this module never dereferences MMIO addresses.
