# Kernel Validation Matrix — K2 through K8

This matrix distinguishes code presence from verified runtime behavior. QEMU evidence applies only to the tested virtual platform and does not establish physical-device support.

| Feature | Architecture/platform | Current evidence | Status |
|---|---|---|---|
| Managed frame pool | Host + QEMU | Bank membership, reservations, owner leases, exhaustion/recovery and large-range release tests | Implemented and tested |
| Multi-bank boot mapping | AArch64/ARMv7-A | Granular 4-KiB identity mapping over fragmented banks/reserved overlays; QEMU partial-memory cases | Implemented and QEMU-tested |
| Frame sharing leases | Host + QEMU | Clone/release/ref-lifetime tests and shared address-space mappings | Implemented and tested |
| Dynamic page-table allocation | Both | Owned table frames, address-space lifecycle, map/unmap/protect, intermediate-table reclamation | Implemented with bounded registries |
| Address-space capacity | Both | Bounded mapping/table/lease registries with explicit exhaustion and recovery tests | Implemented; bounded by documented K2 limits |
| User copy-in/copy-out | Both | Per-page permission walks and architecture fault-fixup paths | Implemented and tested |
| Kernel heap | Both | Fixed 256-KiB kernel heap with allocation/release tests | Implemented; bounded |
| GICv2 dispatch | QEMU virt | Ack/EOI, SPI registration/enable/disable/unregister and bounded IRQ table | Operational for supported GICv2 platform |
| GICv3 | QEMU/other | FDT classifies GICv3 as unsupported | Not implemented |
| Monotonic time | Host + QEMU | Frequency conversion, fractional ticks, counter wrap and live architectural timer | Implemented and tested |
| Deadline service | Host + QEMU | Pollable tagged deadlines, callback expiry/cancel, next-deadline timer programming and generation-safe thread wake | Implemented; 32-entry bounded queue |
| Deferred work | Host + QEMU | 32-entry queue, dedicated kernel worker, budgeted callback execution outside IRQ context | Implemented; callbacks must be bounded |
| Scheduler blocking/wakeup | Host + QEMU | Sleep/block/wake, tick catch-up, generation-safe wake token and live blocked-thread timer wake | Implemented in fixed-slot scheduler |
| Process lifecycle | QEMU virt | Spawn, exit, wait/reap, ELF frame cleanup and rollback stress | Implemented in constrained fixed slots |
| Stable syscall ABI v1 | Both + Zig init | ABI constants and existing syscall set | Partially implemented |
| Full capability syscall API | Both | Handle table primitive exists | Not implemented |
| PL011 | QEMU virt | Serial logging and userspace marker | Operational |
| Architectural timer | QEMU virt | 100-Hz scheduler tick plus earlier one-shot deadline interrupts | Operational |
| VirtIO block read | QEMU virt | Sector read regression | Operational |
| VirtIO block write | QEMU virt | Sector-1 write/read-back marker on AArch64 and ARMv7-A | Operational on QEMU virt |
| VirtIO network | QEMU virt | Transport discovery | Discovery only |
| VirtIO GPU/display | QEMU virt | Transport discovery | Discovery only |
| VirtIO input | QEMU virt | Transport discovery | Discovery only |
| W^X and process permissions | Both | ELF validation, descriptor permissions and user-copy checks | Implemented in bounded address spaces |
| Driver sandboxing/DMA isolation | Both | No complete mechanism | Not implemented |
| Mounted persistent root volume | AArch64/ARMv7-A QEMU virt | NebulaVfs mounts existing NebulaFS v1 or FAT32; unformatted media remains untouched | Implemented and exercised |
| Filesystem reboot persistence | Both architectures | Zig creates and reads `/k6test`; same disk is rebooted and payload revalidated | K8 QEMU qualification |
| Cross-architecture volume compatibility | AArch64 to ARMv7-A handoff | Same retained NebulaFS and FAT32 images mounted by both kernels; exact payload checked after each boot | K8 QEMU qualification |
| Parent/child IPC process churn | Both architectures | 16 repeated user process/IPC/wait/reap cycles with frame-count restoration check | Implemented; bounded stress |
| VirtIO network TX/RX | QEMU virt | Device discovery only | Not implemented |
| VirtIO GPU presentation | QEMU virt | Device discovery; Zig graphics model host-tested | Not hardware integrated |
| VirtIO input delivery | QEMU virt | Device discovery; Zig input model host-tested | Not hardware integrated |
| Kernel-backed service supervision | QEMU virt | Zig service dependency/restart state machine only | Not integrated |
| Physical-device qualification | ARM SoCs/phones | No physical-device test evidence | Not qualified |
| Full K8 qualification | QEMU/physical devices | End-to-end gaps remain | Not complete |

## CI evidence

Validated implementation commit: `7b9fd6145f3fb4d739ae49359919ddaee804ee15`.

| Workflow | Run | Result |
|---|---:|---|
| Host checks | `51538085532` | Passed: formatting, host tests, Clippy |
| Quality | `51538085684` | Passed: Zig/Rust formatting and host test suites |
| ARM build and QEMU boot | `51538085523` | Passed: AArch64/ARMv7-A builds, deterministic bundles, default boots and acceptance matrix |
| Zig userspace U1 | `51538085529` | Passed: both architectures, ABI/runtime, storage/VFS/configuration, U4–U10 integration and ELF validation |

The QEMU acceptance matrix passed **15/15 configurations**. Each configuration reported **48 passed, 0 failed**. Coverage includes AArch64 and ARMv7-A, multiple CPU models, 64/65-MiB and 65,540-KiB partial-memory cases, 1-GiB and 2-GiB RAM, and multi-vCPU/virtualization configurations. The kernel self-tests also reported PASS on both default architecture boots.

A queued, pending, cancelled or in-progress workflow is not a pass. GICv3, SMP execution and physical-device support are not implied by these QEMU results.
