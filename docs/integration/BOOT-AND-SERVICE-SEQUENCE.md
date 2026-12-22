# U10 — Boot and Service Sequence

`zig/integration/boot_plan.zig` encodes and topologically orders the intended dependency sequence: kernel handoff, userspace init, service manager, device services, storage/graphics/input/network, application runtime, system UI and initial applications.

This is a dependency plan only. It is not invoked by the Rust boot path. The current `zig/user/main.zig` is a linkable U1 test entry that reads ticks and exits; it is not a persistent init process. The kernel has no process-create/exec, IPC, filesystem or generic device-service ABI.

A real sequence must be enabled only after kernel process/VM, resource, storage, display/input, network and IPC interfaces exist and have AArch64/ARMv7-A trap tests. Service state transitions in Zig cannot substitute for process supervision.
