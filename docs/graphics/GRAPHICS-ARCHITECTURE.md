# U5 — Graphics architecture

## Software composition

The Zig graphics core uses bounded caller-owned pixel buffers and supports 32-bit XRGB8888/ARGB8888 surface operations, clipped rectangles, pixel writes, blits and pluggable glyph rendering. The window manager provides fixed-capacity window creation/close, move, bounded resize, visibility/focus state, composition, hit testing and pointer focus. Composition is CPU software rendering; accelerated 3D, alpha blending and a process-isolated persistent window server are not implemented.

## Kernel display path

The Rust kernel binds the QEMU VirtIO-MMIO v1 GPU, creates a bounded 2D resource, attaches kernel-owned DMA backing, assigns scanout 0, transfers the framebuffer and flushes the updated rectangle. The Zig compositor presents a complete 320x240 XRGB8888 logical surface through additive ABI v1 syscall 31.

Only the designated init process receives the process-owned GPU write capability. The kernel validates the user range, copies bounded rows into kernel-owned backing, scales to the active scanout mode and performs one transfer/flush after the complete frame is copied. Userspace never receives framebuffer addresses, DMA mappings, queue descriptors or MMIO access.

The AArch64 and ARMv7-A QEMU boot checks require explicit GPU presentation markers. A deterministic post-notify command-timeout test exercises checked reset, DMA revocation and queue/resource/scanout reconstruction; the ambiguous frame is not replayed.

## Remaining limitations

This is a bounded software-composition and 2D scanout path. It does not provide GPU acceleration, multiple displays, hotplug, cursor planes, power management, persistent production window-management services or physical-panel qualification.
