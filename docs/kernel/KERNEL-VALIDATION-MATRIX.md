# Kernel Validation Matrix — K2 through K9

This matrix distinguishes code presence from verified runtime behavior. QEMU evidence applies only to the tested virtual platform and does not establish physical-device support. Rows describing the active K8 branch remain pending until the exact branch head has all required checks green.

| Feature | Architecture/platform | Current evidence | Status |
|---|---|---|---|
| Managed frame pool and leases | Host + AArch64/ARMv7-A | Bank membership, reservations, owner leases, exhaustion/recovery and shared lifetime tests | Implemented with bounded registries |
| Multi-bank boot mapping | AArch64/ARMv7-A | Granular 4-KiB mapping over fragmented banks/reserved overlays; QEMU partial-memory cases | Implemented and QEMU-tested |
| Dynamic page-table allocation | Both | Owned table frames, address-space lifecycle, map/unmap/protect, intermediate-table reclamation | Implemented with bounded capacity |
| User copy-in/copy-out | Both | Per-page permission walks and architecture fault-fixup paths | Implemented and tested |
| Kernel heap | Both | Fixed 256-KiB heap with allocation/release tests | Implemented; bounded |
| GICv2 and timer | QEMU virt | Ack/EOI, bounded IRQ registry, monotonic time, deadlines and deferred work | Operational on supported platform |
| GICv3 | QEMU/other | FDT classifies GICv3 as unsupported | Not implemented |
| Scheduler/process lifecycle | Both + QEMU | Context switching, spawn/exit/wait/reap, ELF cleanup and bounded stress | Implemented in fixed-capacity single-core model |
| IPC and synchronization | Host + QEMU | Bounded parent/child IPC, blocking and nonblocking receive/wait, wakeup and lifecycle regression | Implemented; broader stress remains |
| Stable syscall ABI v1 | Both + Zig init | Process, IPC, file, block, capability, input, Ethernet, GPU, typed device-class, duplicate and direct-child termination | Implemented with bounded kernel-controlled grants |
| Capability syscall API | Both + Zig init | Enumeration, inspection, close/revoke, public device class, owner-local duplicate and attenuating direct-child transfer | Implemented; arbitrary user-created grants unsupported |
| VirtIO block and filesystem | AArch64/ARMv7-A QEMU virt | Sector read/write, NebulaFS v1/FAT32 mount, file syscalls and retained-volume reboot/cross-architecture checks | QEMU-tested; no crash-atomic or flush guarantee |
| VirtIO network | AArch64/ARMv7-A QEMU virt | DHCP offer, capability-checked Ethernet TX/RX, gateway ARP and resident network worker | Bounded polling packet I/O; QEMU-tested |
| UDP and DNS | Zig host + QEMU | Bounded UDP endpoint table and one DNS A-query/response transaction over QEMU networking | Limited qualification; no TCP or general concurrent stack |
| VirtIO GPU/display | AArch64/ARMv7-A QEMU virt | 2D resource/scanout, kernel-owned backing, compositor frame through ABI v1 syscall 31 and resident UI worker | QEMU-tested; no 3D/multiple displays |
| GPU timeout recovery | AArch64/ARMv7-A QEMU virt | Injected post-notify timeout; checked reset, DMA revocation, queue/resource/scanout rebuild; no ambiguous frame replay | Deterministic QEMU fault-injection qualification |
| VirtIO input delivery | AArch64/ARMv7-A QEMU virt | Separate keyboard/pointer queues; injected KEY_A event delivered to process-isolated input broker | QEMU-tested; bounded polling |
| Input runtime recovery | AArch64/ARMv7-A QEMU virt | Injected malformed used-ring completion after real KEY_A; invalid descriptor rejected, reset before DMA revocation and queue rebuild | Deterministic QEMU fault-injection qualification |
| Network timeout recovery | AArch64/ARMv7-A QEMU virt | Injected post-notify TX completion loss; checked reset, DMA revocation, queue rebuild and successful distinct new frame | Deterministic QEMU fault-injection qualification |
| Block timeout recovery | AArch64/ARMv7-A QEMU virt | Injected post-notify sector-read completion loss; caller buffer unchanged, checked reset, DMA revocation, queue rebuild and fresh read | Deterministic QEMU fault-injection qualification |
| Resident service graph | Host + AArch64/ARMv7-A QEMU | Four declared workers, dependency order, readiness, device-capability delegation, heartbeats and bounded restart | K8 branch implementation; final QEMU checks pending |
| Service crash/watchdog recovery | AArch64/ARMv7-A QEMU | Deliberate worker exit, missed-heartbeat termination, wait/reap, restart and reverse-order shutdown markers | K8 branch implementation; final QEMU checks pending |
| Runtime application execution | Host + QEMU | Built-in manifest parser/registry runs inside resident runtime service | Metadata only; generic app exec/package install is K9 |
| Driver sandbox/DMA policy | Host + QEMU | Process-bound resource authorization and direction-checked software DMA mappings | Software policy only; no IOMMU enforcement |
| TCP/DHCP renewal | QEMU | Not yet implemented end-to-end | K9 |
| Flush/crash consistency | QEMU | Generic unsupported flush is reported honestly; no journal/power-loss proof | K9 |
| SMP | QEMU/physical | Secondary CPU execution disabled | Not implemented |
| Physical-device qualification | ARM SoCs/phones | No physical-device test evidence | Not qualified |
| Full QEMU release qualification | QEMU virt | K8 service graph; K9 app/network/storage/release hardening remains | Not complete |

## CI interpretation

Use workflow runs attached to the exact current pull-request head. A queued, pending, cancelled, stale or in-progress workflow is not a pass. K8 requires host tests/Clippy, quality/formatting, Zig userspace, both architecture builds, resident service markers, recovery injections, persistence tests and the 15-configuration QEMU matrix. None of these results imply GICv3, SMP, IOMMU enforcement or physical-device support.
