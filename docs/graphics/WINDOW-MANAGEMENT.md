# U5 — Window management

The Zig window manager uses bounded caller-owned surfaces and supports creation/close, move, resize within backing bounds, visibility/focus state, software composition, hit testing and pointer focus. The compositor renders into a fixed 320x240 XRGB8888 logical frame.

The designated Zig init process presents the composed frame through ABI v1 syscall 31. The Rust kernel validates the user buffer and copies it into kernel-owned VirtIO-GPU backing before scanout transfer/flush. Userspace never receives the framebuffer address or DMA/queue ownership.

The composition path is CPU software rendering. There is no accelerated 3D, alpha blending, damage-region scheduler, multiple displays or persistent process-isolated window server. QEMU scanout qualification does not establish physical display support.
