# K8 — Boot and Service Sequence

The Zig boot plan retains the intended dependency sequence: kernel handoff, userspace init, service manager, device services, storage/graphics/input/network, application runtime, system UI and initial applications.

The Rust boot path starts the embedded Zig init ELF. During QEMU qualification, the designated odd-PID init instance uses the Zig supervisor and ABI v1 to launch three child lifecycle workers sequentially from private copies of the validated embedded ELF. The workers exchange bounded start/readiness/stop messages over kernel-created parent/child IPC channels; init waits for and reaps each child before starting the next. AArch64 and ARMv7-A runs require the supervised-services PASS marker.

The Zig compositor is connected to kernel-owned VirtIO-GPU scanout through ABI v1 syscall 31. The QEMU input path delivers an injected KEY_A event through syscall 27. Network and block timeout recovery are wired; GPU timeout recovery has deterministic QEMU fault-injection coverage; this continuation adds bounded independent input-device queue-fault recovery.

The workers are short-lived qualification processes, not persistent production daemons. Deterministic network/block/input recovery fault injection, complete input handling, long-lived service policy, physical-device support and production display/window-server integration remain open. No production-ready service, display or recovery claim is made.
