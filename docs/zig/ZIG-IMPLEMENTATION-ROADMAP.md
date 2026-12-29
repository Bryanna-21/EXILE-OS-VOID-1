# Zig OS Implementation Roadmap

This roadmap records current integration state, not just source-file presence. A host-tested module or successful cross-link is not evidence of a persistent service running on a device.

| Milestone | Current state | Remaining gate |
|---|---|---|
| U1 — Userspace ABI/runtime | Implemented; Zig init ELF is loaded and executed by the Rust kernel on AArch64/ARMv7-A | Broader ABI conformance and runtime stress |
| U2 — Init/service manager | Bounded service manager and kernel-backed supervisor path; three short-lived workers are QEMU-qualified | Persistent production daemons, manifests and sustained restart policy |
| U3 — Storage/VFS | Rust kernel mounts NebulaFS v1/FAT32 and exposes file syscalls; Zig storage/VFS modules provide additional abstractions | Crash consistency, flush semantics and full Zig app integration |
| U4 — Hardware services | Zig device/service metadata registries; Rust kernel owns actual QEMU device discovery/drivers | Generic userspace device/resource API and physical drivers |
| U5 — Graphics | Software compositor connected to VirtIO-GPU 2D scanout through ABI v1 syscall 31 | Persistent window server, acceleration and physical display |
| U6 — Input | QEMU VirtIO keyboard/pointer event delivery through ABI v1 syscall 27; bounded per-device recovery on PR #90 branch | Deterministic input fault injection, complete input stack and physical devices |
| U7 — Networking | DHCP, raw Ethernet/ARP and one DNS-over-UDP QEMU transaction; bounded Zig UDP endpoint table | TCP, concurrent sockets, DHCP renewal, Wi-Fi and physical NICs |
| U8 — Application runtime | Manifest/package validation and in-memory registry | General app installer, arbitrary executable loading and process launch backend |
| U9 — System applications | Launcher/settings/file-manager/terminal/monitor/network-manager foundations | Wire apps to live APIs and persistent graphical environment |
| U10 — System image | NBI v1 deterministic bundle packaging and integrity verification | Boot-time NBI loading and mounted initramfs/rootfs |

## Qualification policy

The Rust kernel remains authoritative; Zig remains userspace and service infrastructure. Keep AArch64 primary and ARMv7-A compatibility. SMP stays disabled. QEMU evidence does not establish physical-device support. A queued, pending, cancelled or stale workflow is not a pass.
