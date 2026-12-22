# U4–U6 integration report

## Implemented

- U4: fixed-capacity device registry, descriptor validation, MMIO/IRQ conflict detection, lifecycle transitions, device-bound service registration and dependency-ordered startup.
- U5: checked caller-owned pixel surfaces, clipped drawing/blit, pluggable bitmap glyph rendering, display mode/framebuffer validation and presentation callback, window lifecycle/focus and software composition.
- U6: tagged touch/keyboard/pointer events, bounded FIFO, device registration/validation, touch coordinate transforms, key state and focused-window routing.
- Tests are deterministic host-side tests with explicitly local memory fixtures.

## Verified repository boundary

The inspected Rust kernel exposes yield, sleep, exit, ticks and bounded UART write. It has boot-time FDT parsing for RAM/CPU/PSCI/GICv2, PL011 UART, GICv2 and timer support. It does not expose a generic device tree, device/resource handles, user MMIO mappings, interrupt subscription, framebuffer, input, IPC or shared-buffer interfaces.

## Not claimed

No physical hardware discovery, storage driver integration, userspace serial driver, display output on QEMU, GPU acceleration, touchscreen, keyboard or pointer hardware operation is claimed. The current tests verify software algorithms and service state machines only.

## Required kernel-track work

1. Export validated FDT/platform device descriptors and resource capabilities to privileged driver services.
2. Provide safe MMIO mapping and interrupt subscription/acknowledgement APIs.
3. Provide device lifecycle/resource ownership and driver-service IPC.
4. Add a QEMU virt display device and framebuffer handoff with cache/format/stride guarantees.
5. Add a QEMU input device (e.g. virtio-input) with safe event delivery.
6. Add shared-memory buffers and process/IPC interfaces for compositor and window server.
7. Add AArch64 and ARMv7-A trap/permission tests for all new interfaces.

## Test scope

The `platform-tests` target runs host tests for registry/service logic, graphics surfaces/display/window composition, and input event validation/routing. Cross-architecture CI additionally compiles the existing freestanding U1 userspace for AArch64 and ARMv7-A. Those builds do not establish hardware support.
