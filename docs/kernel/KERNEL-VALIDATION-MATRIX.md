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
| Stable syscall ABI v1 | Both + Zig init | ABI constants and existing syscall set; additive syscall 27 returns validated VirtIO input events under a read-only process capability | Partially implemented |
| Capability syscall API | Both + Zig init | ABI v1 syscalls 22–25: owner-scoped enumeration, inspection, close/revoke and parent/child rights-attenuating transfer; live init tests enumerate device/file grants and close a file grant | Implemented with kernel-controlled grant creation; arbitrary user-created objects are intentionally unsupported |
| PL011 | QEMU virt | Serial logging and userspace marker | Operational |
| Architectural timer | QEMU virt | 100-Hz scheduler tick plus earlier one-shot deadline interrupts | Operational |
| VirtIO block read | QEMU virt | Sector read regression | Operational |
| VirtIO block write | QEMU virt | Sector-1 write/read-back marker on AArch64 and ARMv7-A | Operational on QEMU virt |
| VirtIO network | AArch64/ARMv7-A QEMU virt | DHCPDISCOVER/OFFER plus capability-checked ABI v1 frame send/receive and gateway ARP request/reply smoke test | Bounded polling packet I/O; QEMU-tested |
| VirtIO GPU/display | QEMU virt | Transport discovery | Discovery only |
| VirtIO input | QEMU virt | Device ID 18 registry binding; separate keyboard/pointer eight-entry event queues; validated used-ring completions | Operational polling event delivery on QEMU virt |
| W^X and process permissions | Both | ELF validation, descriptor permissions and user-copy checks | Implemented in bounded address spaces |
| Driver sandbox policy | Host + QEMU | Process-bound active-device assignment, MMIO/IRQ subrange checks, generation-tagged direction-checked DMA descriptor mappings, detach revocation | Software policy implemented and host-tested; no IOMMU enforcement or complete user-mode driver runtime |
| Mounted persistent root volume | AArch64/ARMv7-A QEMU virt | NebulaVfs mounts existing NebulaFS v1 or FAT32; unformatted media remains untouched | Implemented and exercised |
| Filesystem reboot persistence | Both architectures | Zig creates and reads `/k6test`; same disk is rebooted and payload revalidated | K8 QEMU qualification |
| Cross-architecture volume compatibility | AArch64 to ARMv7-A handoff | Same retained NebulaFS and FAT32 images mounted by both kernels; exact payload checked after each boot | K8 QEMU qualification |
| Parent/child IPC process churn | Both architectures | 16 repeated user process/IPC/wait/reap cycles with frame-count restoration check | Implemented; bounded stress |
| VirtIO network TX/RX | AArch64/ARMv7-A QEMU virt | ABI v1 syscalls 28/29 copy bounded Ethernet frames through kernel-owned DMA queues; Zig init validates a gateway ARP reply | Implemented on QEMU virt; no sockets/TCP/UDP |
| VirtIO GPU presentation | QEMU virt | Device discovery; Zig graphics model host-tested | Not hardware integrated |
| VirtIO input delivery | AArch64/ARMv7-A QEMU virt | QEMU monitor injects KEY_A; kernel syscall 27 copies the validated event to init; Zig input service accepts and consumes it; boot requires explicit PASS marker | Hardware-backed QEMU path; bounded polling only |
| Kernel-backed service supervision | Host tests + ABI v1 backend | Bounded supervisor calls spawn/wait, tracks child PIDs and applies restart policy with fake-backend tests | Software component implemented; boot service table and live QEMU restart not qualified |
| Device recovery policy | Host | Generation-safe quiesce/reset/retry state machine; stale-generation, backoff, fatal and retry-exhaustion tests | Policy implemented; concrete driver reset/queue rebuild not wired |\n| Window compositor | Host | Bounded window composition, display backend callback, topmost hit-test/focus and hidden-window tests | Software component implemented; no kernel GPU framebuffer/user display syscall |\n| Physical-device qualification | ARM SoCs/phones | No physical-device test evidence | Not qualified |
| Full K8 qualification | QEMU/physical devices | End-to-end gaps remain | Not complete |

## CI evidence

Validated K8 code commit: `cb5b74d2e1cdc13fd064d5d33f290b9ea2d642a3`.

| Workflow | Run | Result |
|---|---:|---|
| Host checks | `52133139141` | Passed: Rust formatting, host tests, Clippy |
| Quality | `52133139067` | Passed: Zig/Rust formatting and Zig host test suites |
| ARM build and QEMU boot | `52133139131` | Passed: AArch64/ARMv7-A builds, persistent filesystem reboot sequences, 15/15 QEMU matrix cases and artifact upload |
| Zig userspace U1 | `52133139137` | Passed: both architectures, ABI/runtime, storage/VFS/configuration, U4–U10 integration and ELF validation |

The K8 QEMU acceptance matrix passed **15/15 configurations** on code commit `cb5b74d2e1cdc13fd064d5d33f290b9ea2d642a3`; every case reached `SELFTEST: PASS` with no `[FAIL]`, `FATAL` or `PANIC` marker. The subsequent input-delivery milestone adds a separate explicit Zig userspace marker for a QEMU-injected KEY_A event; its final CI evidence is recorded in the pull request. Coverage includes AArch64 and ARMv7-A, multiple CPU models, 64/65-MiB and 65,540-KiB partial-memory cases, 1-GiB and 2-GiB RAM, and multi-vCPU/virtualization configurations. Default boots on both architectures also passed the 16-cycle parent/child IPC lifecycle and frame-reclamation regression.

A queued, pending, cancelled or in-progress workflow is not a pass. GICv3, SMP execution and physical-device support are not implied by these QEMU results.


| VirtIO GPU timeout recovery | AArch64/ARMv7-A QEMU virt | Command timeout enters generation-safe recovery; reset precedes DMA revocation; queue/resource/scanout rebuilt; ambiguous frame is not replayed | Passed: deterministic post-notify timeout injection and recovery on AArch64 and ARMv7-A |
