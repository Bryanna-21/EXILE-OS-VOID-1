# K8 — Boot and Service Sequence

`zig/integration/boot_plan.zig` retains the full intended dependency sequence: kernel handoff, userspace init, service manager, device services, storage/graphics/input/network, application runtime, system UI and initial applications.

The Rust boot path now starts the embedded Zig init ELF. During its QEMU qualification path, the odd-PID init instance uses the Zig supervisor and ABI v1 to launch three child lifecycle workers sequentially from private copies of the validated embedded ELF. The workers exchange bounded start/readiness/stop messages over kernel-created parent/child IPC channels; init waits for and reaps each child before starting the next. This keeps peak child-process use within the bounded QEMU process budget. AArch64 and ARMv7-A QEMU runs require the `NEBULA-INIT: supervised services PASS` marker.

The workers are short-lived qualification processes, not the final persistent service daemons. The compositor still presents through a generic software display callback and is not connected to the kernel-owned VirtIO GPU framebuffer. Concrete VirtIO transport reset/queue recovery is also not wired to the generation-safe recovery policy. Those remain explicit K8 integration gates; no production-ready service, display or recovery claim is made.
