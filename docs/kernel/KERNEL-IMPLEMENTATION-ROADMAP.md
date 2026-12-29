# Nebula Mobile Rust Kernel — Implementation Roadmap

**K8 roadmap snapshot:** updated for deterministic VirtIO recovery qualification  
**Current K8 continuation branch:** `kernel/k8-deterministic-virtio-recovery-qualification-2026-12-29`

Rust remains the authoritative `no_std` kernel. Assembly is limited to CPU entry, exception vectors, context switching and privilege transitions. Zig remains userspace and system-services code. SMP stays disabled.

## K1 — Boot and architecture foundations

K1 and its FDT/boot-contract hardening are present in main. AArch64 and ARMv7-A QEMU virt boot paths remain the supported integration baseline. Secondary CPU execution remains disabled.

## K2 — Dynamic memory management

**Complete.** PR #24 is merged into main.

- Managed frame-pool reservations, usable-page membership, generational owner-bound leases and shared lease lifetime.
- Multi-bank/reserved-overlay RAM identity mapping at 4-KiB granularity on AArch64 and ARMv7-A.
- Dynamically owned page-table frames, address-space creation/destruction, arbitrary validated map/unmap/protect ranges, shared mappings, and intermediate-table reclamation.
- Process ELF image and private stack ownership through managed address spaces, including guard-page isolation.
- Transactional rollback and bounded registry exhaustion/recovery, plus allocation-pressure, process-lifecycle and QEMU memory-map qualification.

See K2-MEMORY-MANAGEMENT.md for the exact bounded limits and validation record.

## K3 — Interrupts and timers

**Complete for the supported GICv2 QEMU virt platform.**

- Checked GICv2 SPI enable/disable and a bounded IRQ registry with registration, dispatch and unregister.
- Frequency-aware monotonic nanosecond timekeeping.
- Generation-tagged pollable and callback deadlines, hardware timer reprogramming to the next deadline/tick, and scheduler tick catch-up.
- Generation-safe timed thread wakeups and a dedicated deferred-work kernel worker that executes callbacks outside interrupt context.
- Host tests, live-kernel regressions and the full 15-configuration QEMU matrix pass on implementation commit `7b9fd6145f3fb4d739ae49359919ddaee804ee15`.

GICv3, FIQ policy, interrupt affinity, nested interrupt policy and SMP-safe controller locking remain unsupported. The scheduler retains 100-Hz tick preemption; deadline timers add higher-resolution wakeups, not a replacement preemption model. Device-specific handlers are integrated with the operational drivers under K6.

See K3-INTERRUPT-TIMER-SUBSYSTEM.md.

## K4 — Multitasking and synchronization (partially implemented)

AArch64 and ARMv7-A context switching and fixed-slot preemption are integrated with process IDs, ELF lifecycle and cleanup. Bounded generation-tagged FIFO wait queues, kernel mutex state, lock-order diagnostics, blocking SYS_RECV and blocking parent/child SYS_WAIT are implemented with trap-frame retry on both architectures. These mechanisms are serialized by the IRQ-masked single-core critical section; they are not SMP-safe. Contention, cancellation, child-fault wakeup and unified thread/resource lifecycle ownership remain incomplete. K8 adds 16 repeated parent/child IPC process lifecycles with frame-count restoration as a bounded regression.

See K4-MULTITASKING.md.

## K5 — Syscall ABI and kernel services (partially implemented)

ABI v1 exposes process spawn/wait, bounded blocking parent/child IPC, PID, one-page data mapping, block sector read/write and file open/read/write/seek/close/directory-read operations. User buffers receive page-by-page permission checks and bounded kernel-buffer copy-in/copy-out; K7 adds narrow architecture-specific user-copy fault recovery and process-owned block/file/IPC rights enforcement. K7 adds capability enumeration, inspection, close and restricted transfer syscalls to ABI v1; arbitrary userspace object creation/grant, arbitrary service channels and a complete Zig ABI contract remain outstanding.

See K5-SYSCALL-AND-KERNEL-ABI.md.

## K6 — Driver framework and devices (partially implemented)

PL011, GICv2, architectural timer and VirtIO block sector reads/writes are used on QEMU virt. The bounded driver registry provides vendor/device matching, generation-tagged device handles, MMIO/IRQ resource claims and lifecycle transitions; the live VirtIO block device is bound and activated through it. The kernel mounts validated NebulaFS v1 or FAT32 media through `NebulaVfs` and exposes file open/read/write/seek/close/directory syscalls to Zig userspace. K8 qualifies reboot and cross-architecture persistence for both filesystems. VirtIO block I/O remains a serialized polling single-request queue without a negotiated flush barrier. K8 also binds a polling VirtIO-MMIO v1 network transport with bounded RX/TX queues and a DHCP request/offer smoke test on QEMU. VirtIO GPU now has a bounded polling 2D scanout path with a kernel-owned DMA-authorized framebuffer and QEMU presentation marker. VirtIO keyboard/pointer input has bounded polling event queues and a capability-checked ABI v1 read path. The Zig software compositor is connected to VirtIO-GPU scanout through ABI v1 syscall 31. Interrupt-driven queues, persistent window/input services and physical-device drivers remain outstanding.

See K6-DRIVER-FRAMEWORK.md.

## K7 — Security and isolation (partially implemented)

ELF W^X checks, page-kind permissions, private address spaces and stack guards, owner-bound frame leases, generational handles, and architecture-specific recoverable user-copy fixups are present. The K7 hardening branch adds process-owned file and parent/child IPC channel capabilities, capability enumeration/inspection/close/restricted-transfer syscalls, MMIO/IRQ resource authorization, a process-bound software driver sandbox policy, and direction-checked DMA descriptor mappings. These software controls are host-tested, but they do not replace a hardware IOMMU. The current QEMU virt platform has no configured IOMMU path, and the sandbox policy is not yet a complete isolated user-mode driver runtime. Comprehensive fuzzing, fault-injection campaigns and independent security review remain outstanding; K7 is not considered fully qualified.

See K7-SECURITY-AND-ISOLATION.md.

## K8 — Integration and qualification (partially implemented)

K8 validates user-mode file syscalls on retained NebulaFS v1 and FAT32 disk images through AArch64 first boot, AArch64 reboot, ARMv7-A cross-architecture mount, and ARMv7-A reboot. QEMU artifacts retain test volumes and per-boot serial logs. Kernel self-test repeats 16 parent/child IPC process lifecycles and checks frame reclamation; the 15-configuration QEMU acceptance matrix remains required.

The QEMU VirtIO network path now performs DHCP discovery and hands a validated lease to Zig init. This continuation adds process-capability-checked ABI v1 Ethernet frame send/receive (syscalls 28/29), bounded kernel copy-in/copy-out and RX descriptor recycling. Zig init sends an ARP request for the configured gateway and validates the reply against its local MAC/IP. Both AArch64 and ARMv7-A boots must emit an explicit packet TX/RX PASS marker. This is raw packet I/O plus a bounded single-transaction UDP/DNS path, not a general socket API or complete TCP/IP stack.

VirtIO GPU 2D scanout and input event delivery are QEMU-tested. The Zig software compositor is connected to kernel-owned VirtIO-GPU scanout through ABI v1 syscall 31. A bounded three-worker supervisor lifecycle is boot-qualified through child ELF loading, IPC handshakes and wait/reap; workers are short-lived qualification tasks, not persistent production daemons. Network, block, GPU and input recovery paths are wired. The dedicated `GPU_TIMEOUT_TEST=1` qualification build injects network and block post-notify completion loss, GPU post-notify completion loss, and a malformed input used-ring completion after the first real KEY_A press; the QEMU boot script requires explicit PASS markers on both architectures. UDP endpoint sockets exist in Zig, and QEMU validates one DNS-over-UDP transaction. Complete input handling, TCP, DHCP renewal, persistent service daemons, broader stress/security campaigns and physical-device qualification remain outstanding. K8 remains partial; no production-readiness claim is made.

See K8-INTEGRATION-AND-QUALIFICATION.md and KERNEL-VALIDATION-MATRIX.md.
## CI and branch policy

Historical K8 baseline validation on `cb5b74d2e1cdc13fd064d5d33f290b9ea2d642a3` (not the current PR #90 head): Host checks **52133139141**, Quality **52133139067**, ARM build/QEMU **52133139131**, and Zig userspace U1 **52133139137** all passed. The ARM/QEMU run passed the persistent NebulaFS/FAT32 reboot and cross-architecture sequences, the 15-configuration acceptance matrix and artifact upload. Every subsequent code milestone must also pass formatting, host tests, Clippy, AArch64/ARMv7-A build/link, Zig userspace checks and applicable QEMU tests. A pending, cancelled or incomplete workflow is not a pass.

K8 integration and qualification is the active milestone after K7. The current continuation integrates input-device runtime recovery; see K8-INTEGRATION-AND-QUALIFICATION.md for exact evidence and remaining fault-injection limits. Keep ABI v1 and the established AArch64/ARMv7-A boot contracts compatible; do not enable SMP or claim physical-device readiness from QEMU. Do not merge without explicit user authorization. Preserve the existing U-series/R-series work and report only tested functionality.
