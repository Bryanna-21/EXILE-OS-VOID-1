# U5 — Graphics architecture

The software graphics core uses caller-owned pixel buffers and performs bounded 32-bit XRGB8888/ARGB8888 surface operations, clipped rectangles, pixel writes, blits and pluggable 5×7 glyph rendering. It is independent of display hardware.

The window manager provides fixed-capacity window creation/close, move, bounded resize, visibility/focus state, and deterministic slot-order composition with target clipping. Composition is CPU software rendering; there is no GPU acceleration, alpha blending, damage-region scheduler or process-isolated window server yet.

All memory is supplied by the caller. The current kernel has no framebuffer mapping or graphics syscalls.
