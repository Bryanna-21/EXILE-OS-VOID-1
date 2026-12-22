# Nebula Mobile Rust Kernel — Implementation Roadmap

**Verified main base for this programme:** `16b91784d0c4b12752161edeb9e9d618c36f8d82`  
**Implementation branch:** `kernel/k2-k8-accelerated-completion`

Rust remains the authoritative `no_std` kernel. Assembly is limited to CPU entry, exception vectors, context switching and privilege transitions. Zig remains userspace and system-services code. SMP stays disabled.

## K1 — Boot and architecture foundations

K1 and its FDT/boot-contract hardening are present in the verified main baseline. AArch64 and ARMv7-A QEMU boot paths remain the supported integration baseline. Secondary CPU execution remains disabled.

## K2 — Dynamic memory management (partially implemented)

Implemented in this branch:
- Managed frame-pool reservations and usable-page membership, with a separate 2,048-entry static owner-lease store.
- Generational owner-bound frame leases, including shared lease lifetime and final-release reclamation.
- Process ELF frames allocated/released through owner leases.
- Checked AArch64 and ARMv7-A leaf mapping, walk, unmap and permission-update helpers, wired into user ELF page mapping with TLB invalidation.
- Page-by-page user-buffer mapping/permission checks and bounded kernel copy-in/copy-out for current syscall buffers.

Remaining:
- Multi-bank boot mapping and allocator handoff.
- Dynamic page-table allocation/reclamation and general address-space creation/destruction.
- Kernel heap, guard pages, full page-table ownership and exception-fixup-safe user copies.
- General shared-memory mappings and allocation-pressure stress.

See K2-MEMORY-MANAGEMENT.md.

## K3 — Interrupts and timers (partially implemented)

Added a bounded interrupt registry, GICv2 SPI enable/disable, monotonic time conversion, deadline queue and deferred-work queue. Kernel trap dispatch uses the registry for non-timer IRQs. GICv3, callback-driven deadline wakeups, a dedicated deferred worker, FIQ policy and SMP-safe routing remain outstanding.

See K3-INTERRUPT-TIMER-SUBSYSTEM.md.

## K4 — Multitasking and synchronization (partially implemented)

Existing architecture context switching, fixed-slot preemption, process IDs, ELF process lifecycle and cleanup remain. Scheduler state now includes blocked/wake and priority controls with host tests. General wait queues, mutexes, spinlocks, blocking IPC/wait integration and SMP are not complete.

See K4-MULTITASKING.md.

## K5 — Syscall ABI and kernel services (partially implemented)

ABI v1, process spawn/wait, bounded IPC, handles, one-page data mapping and block sector read/write syscall numbers exist. Syscall user buffers now receive page-by-page permission checks and bounded copy-in/copy-out. A complete capability syscall family, blocking IPC, exception-table fault recovery and complete Zig ABI contract remain outstanding.

See K5-SYSCALL-AND-KERNEL-ABI.md.

## K6 — Driver framework and devices (partially implemented)

PL011, GICv2, architectural timer and VirtIO block sector reads are used on QEMU virt. VirtIO block sector writes are verified by a sector-1 write/read-back regression on AArch64 and ARMv7-A QEMU virt. Network, GPU and input are discovery-only; no packet I/O, display presentation or input event delivery is qualified. A generic driver lifecycle, DMA ownership, request queues, mounted filesystem, network packet I/O and display/input delivery remain outstanding.

See K6-DRIVER-FRAMEWORK.md.

## K7 — Security and isolation (partially implemented)

ELF W^X checks, page-kind permissions, owner-bound frame leases, generational handles and per-page syscall buffer permission checks are present. Driver sandboxing, DMA/IOMMU policy, full capability enforcement, guard pages, fault fixups and systematic fuzz/fault campaigns remain outstanding.

See K7-SECURITY-AND-ISOLATION.md.

## K8 — Integration and qualification (not complete)

Host, Quality, ARM/QEMU and Zig userspace workflows passed on the implementation code commit `9837a21aefca475c1f9e25581c1375c2de6dedd8`. The current documentation-only branch tip also passed Host, Quality and ARM/QEMU. Full-system network, display, input, broader process/thread/IPC stress, failure recovery and physical-device qualification are not complete. No production-readiness claim is made.

See K8-INTEGRATION-AND-QUALIFICATION.md and KERNEL-VALIDATION-MATRIX.md.

## CI and branch policy

Latest validation on `9837a21aefca475c1f9e25581c1375c2de6dedd8`: Host `51146523440`, Quality `51146523465`, ARM build/QEMU `51146523442`, Zig userspace U1 `51146523448` all passed. Every subsequent code milestone must also pass formatting, host tests, Clippy, AArch64/ARMv7-A build/link, Zig userspace checks and applicable QEMU tests. A pending, cancelled or incomplete workflow is not a pass.

Keep K2/K3 contracts compatible, then validate K4 before widening K5/K6 integration. Do not enable SMP. Do not merge without explicit user authorization. Preserve the existing U-series/R-series work and report only tested functionality.
