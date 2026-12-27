# Nebula Mobile Rust Kernel — Implementation Roadmap

**Verified K7-integrated main base:** `276272860892f47d56ee8f4d87fc093543437a49`  
**Current K8 qualification branch:** `kernel/k8-persistent-volume-qualification`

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

Existing architecture context switching, fixed-slot preemption, process IDs, ELF process lifecycle and cleanup remain. Scheduler state includes blocked/wake and priority controls, generation-safe deadline wakeups, and tick catch-up. General wait queues, mutexes, spinlocks, blocking IPC/wait integration and SMP are not complete.

See K4-MULTITASKING.md.

## K5 — Syscall ABI and kernel services (partially implemented)

ABI v1, process spawn/wait, bounded IPC, handles, one-page data mapping and block sector read/write syscall numbers exist. Syscall user buffers receive page-by-page permission checks and bounded copy-in/copy-out. A complete capability syscall family, blocking IPC and a complete Zig ABI contract remain outstanding.

See K5-SYSCALL-AND-KERNEL-ABI.md.

## K6 — Driver framework and devices (partially implemented)

PL011, GICv2, architectural timer and VirtIO block sector reads/writes are used on QEMU virt. The bounded driver registry provides vendor/device matching, generation-tagged device handles, MMIO/IRQ resource claims and lifecycle transitions; the live VirtIO block device is bound and activated through it. The kernel mounts validated NebulaFS v1 or FAT32 media through `NebulaVfs` and exposes file open/read/write/seek/close/directory syscalls to Zig userspace. K8 adds reboot and cross-architecture persistence qualification for both filesystems. VirtIO block I/O remains a serialized polling single-request queue; the transport does not negotiate a flush barrier. Network, GPU and input are discovery-only. Interrupt-driven request queues, operational network packet I/O, hardware-backed display/input delivery and physical-device drivers remain outstanding.

See K6-DRIVER-FRAMEWORK.md.

## K7 — Security and isolation (partially implemented)

ELF W^X checks, page-kind permissions, private address spaces and stack guards, owner-bound frame leases, generational handles, and architecture-specific recoverable user-copy fixups are present. The K7 hardening branch adds process-owned file and parent/child IPC channel capabilities, MMIO/IRQ resource authorization in the driver registry, a bounded software DMA descriptor domain for the VirtIO block queue, and adversarial range/DMA/handle tests. The software DMA domain constrains descriptors but is not a hardware IOMMU. The current QEMU virt platform has no IOMMU path, and drivers still execute as trusted kernel code rather than isolated user-mode services. Systematic fuzzing, fault-injection campaigns and independent security review remain outstanding; K7 is not considered fully qualified.

See K7-SECURITY-AND-ISOLATION.md.

## K8 — Integration and qualification (partially implemented)

K8 now exercises real user-mode file syscalls on retained NebulaFS v1 and FAT32 disk images. Each format is tested through an AArch64 first boot, AArch64 reboot, ARMv7-A cross-architecture mount, and ARMv7-A reboot; every later boot verifies the exact file payload rather than rewriting it. QEMU disk images and per-boot serial logs are retained as CI artifacts. The kernel self-test also repeats 16 parent/child IPC process lifecycles and checks frame reclamation. The existing 15-configuration QEMU acceptance matrix remains required.

Operational network TX/RX, GPU presentation, input delivery, kernel-backed service supervision, a complete general capability syscall family, comprehensive stress/fault-injection, device recovery, physical-device qualification and release qualification remain outstanding. K8 is not complete and no production-readiness claim is made.

See K8-INTEGRATION-AND-QUALIFICATION.md and KERNEL-VALIDATION-MATRIX.md.

## CI and branch policy

Latest K3 validation on `7b9fd6145f3fb4d739ae49359919ddaee804ee15`: Host checks **51538085532**, Quality **51538085684**, ARM build/QEMU **51538085523**, and Zig userspace U1 **51538085529** all passed. Every subsequent code milestone must also pass formatting, host tests, Clippy, AArch64/ARMv7-A build/link, Zig userspace checks and applicable QEMU tests. A pending, cancelled or incomplete workflow is not a pass.

K8 integration and qualification is the active milestone after K7. Keep ABI v1 and the established AArch64/ARMv7-A boot contracts compatible; do not enable SMP or claim physical-device readiness from QEMU. Do not merge without explicit user authorization. Preserve the existing U-series/R-series work and report only tested functionality.
