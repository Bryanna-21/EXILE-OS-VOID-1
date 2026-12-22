# U5 — Display stack

The display contract validates dimensions, stride, pixel format and caller-provided framebuffer capacity. A backend callback receives a completed frame and mode description. Tests use an explicit in-memory presentation fixture.

The current Rust kernel has no display controller discovery, framebuffer handoff, device mapping or display syscall. The QEMU virt platform's PL011 UART/GIC/timer support does not constitute a display driver. Therefore this milestone does not claim QEMU framebuffer output or physical display operation. A real backend requires a kernel-validated framebuffer or a privileged Zig driver with explicit resource capabilities.
