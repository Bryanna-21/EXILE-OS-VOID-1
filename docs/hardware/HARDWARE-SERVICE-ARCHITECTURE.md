# U4 — Hardware service architecture

## Implemented Zig foundation

- `zig/hardware/device.zig` defines typed device descriptors, bounded registration/enumeration, MMIO and IRQ conflict checks, and lifecycle transitions.
- `zig/hardware/services.zig` defines fixed-capacity device-bound service registration and dependency-ordered startup transitions.
- `zig/hardware/console.zig` chunks diagnostics to the kernel's 128-byte SYS_WRITE limit and uses the existing UART syscall.
- `zig/hardware/clock.zig` exposes scheduler ticks, sleep and cooperative yield from the U1 runtime.

These Zig registries are policy/metadata abstractions; they do not directly probe hardware or dereference MMIO addresses.

## Rust platform and driver boundary

The Rust kernel validates the boot DTB and discovers supported RAM, CPU, PSCI, GICv2, PL011 and VirtIO-MMIO resources. It initializes PL011, GICv2 and the architectural timer, and binds the supported QEMU VirtIO block, network, GPU and input transports through kernel-owned drivers and the bounded driver registry.

Selected operations are exposed to init through ABI v1 syscalls and process-owned capabilities: block/file operations, input event reads, bounded Ethernet frame I/O, GPU compositor frame submission, process lifecycle and IPC. The kernel retains MMIO, queue descriptors and DMA backing; Zig userspace does not receive raw MMIO or DMA authority.

This is not a generic userspace driver framework. Arbitrary platform-node discovery, general device-control syscalls, userspace MMIO mapping, interrupt subscription, IOMMU-backed isolation and physical-device/SoC support are not claimed.

## Resource policy

MMIO ranges are half-open [start,end). The kernel driver registry validates resource claims and generation-tagged device lifecycle. The Zig hardware registry separately rejects overlapping ranges and duplicate IRQ assignments in its metadata model. IRQ sharing is not supported by that initial Zig registry.
