# U5 — Display stack

The software display contract validates dimensions, stride, pixel format and caller-provided framebuffer capacity. The Zig compositor composes bounded software surfaces into a 320x240 XRGB8888 logical frame.

The Rust kernel binds the QEMU VirtIO-MMIO v1 GPU, creates a bounded 2D resource, attaches kernel-owned DMA backing, assigns scanout 0, transfers the framebuffer and flushes the updated rectangle. ABI v1 syscall 31 accepts a complete validated compositor frame from the designated init process; the kernel copies bounded rows into kernel-owned backing and retains all framebuffer, queue, DMA and MMIO ownership.

AArch64 and ARMv7-A QEMU boots require explicit GPU presentation markers. Deterministic post-notify timeout injection exercises GPU reset and resource/scanout reconstruction without replaying the ambiguous frame. This does not claim accelerated 3D, multiple displays, hotplug, physical display output or production window-server integration.
