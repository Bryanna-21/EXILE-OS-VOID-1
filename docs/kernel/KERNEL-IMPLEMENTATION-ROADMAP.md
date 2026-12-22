# Nebula Mobile Rust Kernel — Implementation Roadmap

K1 merged into main at 3e3fee4afc1bec829e1533000262e707b066a244.
K2–K8 implementation branch: kernel/k2-k8-complete-kernel-foundation (based on that main HEAD).
Policy: Rust remains the kernel language. Assembly is limited to CPU entry, exception vectors and context-switch primitives. Zig remains outside the kernel.

## K0 — Gap assessment (current)
Inventory source, assembly, linkers, tests, scripts, CI and docs. Classify evidence honestly. Produce the three K0 documents. Exit only when the inventory and dependency order are reviewed; no implementation is implied.

## K1 — Boot and architecture foundations (implementation in progress on kernel/k1-boot-architecture-foundations)
Scope:
- Define explicit AArch64 and ARMv7-A boot contracts, DTB input registers and supported EL transitions.
- Separate CPU feature discovery, early console, architecture setup and platform discovery.
- Harden FDT handoff and reserved-region handling before memory ownership transfer. Current branch validates the DTB pointer before slice construction, checks header/block layout, and exposes bounded memory/reservation records; multi-bank allocation remains deferred to K2.
- Define cache-line-aligned per-CPU records and secondary CPU offline topology groundwork; keep SMP disabled. No secondary-core startup is enabled.
- Retain current QEMU boot path as fallback.

Primary files: src/arch/a64_boot.S, src/arch/a32_boot.S, src/arch/a64.rs, src/arch/a32.rs, src/fdt.rs, src/kernel.rs and linker scripts.
Verification: both targets assemble/link/boot; EL1/EL2 and SVC/HYP paths; malformed/overlap/reserved DTB tests; no false success marker. K1 exit is not met until final branch CI and both QEMU regressions pass.

## K2 — Memory management (in progress)
Implemented slice: managed frame pool with usable-bank membership, boot-reservation tracking, discontiguous-range unit coverage, and kernel boot integration. See K2-MEMORY-MANAGEMENT.md. This does not yet complete dynamic VM, page-table ownership, heap, reference counting or fault-safe user access. The boot MMU still requires one contiguous RAM bank.

Remaining scope:
- Represent multiple RAM banks and reserved regions.
- Add explicit frame ownership/reservation APIs and harden arithmetic.
- Add dynamic page-table allocation, map/unmap/protect, translation permissions and TLB maintenance.
- Add kernel heap only after allocator/mapping lifecycle is reliable.
- Add process address-space construction/destruction and rollback.
- Add guard pages and enforce W^X on both architectures.

Primary files: src/frame.rs, src/pt.rs, src/pt32.rs, architecture MMU code and src/kernel.rs.
Verification: boundary/overflow/exhaustion tests; page-table walk/mapping tests; permission matrix; map/unmap/reuse; isolation; QEMU stress and allocation-failure injection.

## K3 — Interrupts and timers
Scope:
- Define architecture-independent interrupt-controller and handler contracts.
- Retain GICv2 for QEMU; add GICv3 distributor/redistributor support only with validated discovery and system-register access.
- Add interrupt registration, dispatch, masking, EOI/deactivation and routing.
- Add timer abstraction, monotonic time and missed-tick behavior.
- Establish interrupt-safe critical-section and lock policy.

Primary files: src/virt.rs, src/fdt.rs, src/kernel.rs and architecture files.
Verification: GICv2 regression; GICv3 QEMU tests where supported; spurious/shared IRQ tests; timer accuracy and interrupt-storm stress. GICv3 is not complete until exercised.

## K4 — Multitasking
Scope:
- Separate process and thread objects, lifecycle, kernel stacks and per-CPU state.
- Specify context-switch contracts and register-preservation tests.
- Add synchronization primitives, wait queues and scheduler preemption rules.
- Enable SMP only after per-CPU interrupt and synchronization prerequisites.
- Ensure deterministic cleanup on exit and partial construction.

Primary files: src/sched.rs, src/kernel.rs and architecture trap/context code.
Verification: scheduler property/stress tests, slot reuse, register preservation, preemption, sleep/wake, and race tests before SMP defaults.

## K5 — Kernel interfaces
Scope:
- Version and document the syscall ABI for Zig userspace.
- Add validated syscall dispatch and structured errors.
- Implement fault-safe copyin/copyout using address-space metadata and fault recovery.
- Add process/thread, time, memory and resource calls as backing services land.
- Define handles, ownership and permission checks.

Primary files: src/kernel.rs, src/uaccess.rs, architecture syscall entry code and docs/kernel ABI specifications.
Verification: both-architecture ABI conformance; invalid number/argument/pointer tests; overflow/cross-boundary cases; separately built userspace caller.

## K6 — Essential drivers
Scope:
- Put QEMU PL011/GIC behind explicit driver/HAL interfaces.
- Add device discovery and driver matching.
- Prioritize serial and timer, then storage/block foundations, display/framebuffer and input.
- Isolate SoC drivers and require a selected physical target plus hardware documentation.
- Do not infer phone support from QEMU models.

Primary files: src/virt.rs, src/fdt.rs and new src/hal/ and src/drivers/ modules.
Verification: QEMU device tests, MMIO model tests where useful, error/timeout tests, separate physical-device validation.

## K7 — Security and isolation
Scope:
- Enforce privilege boundaries, process address-space separation and W^X.
- Add capability/permission model and resource validation.
- Add kernel/user stack protection, guarded mappings and safe user-memory APIs.
- Define fault containment and panic policy; audit unsafe code.
- Evaluate ASIDs, KASLR and architecture mitigations without claiming absent protections.

Verification: negative permission/isolation tests, syscall fuzz/property tests, fault injection, static analysis and independent review.

## K8 — Integration and reliability
Scope:
- Integrate Zig userspace against the versioned Rust syscall ABI.
- Run end-to-end boot, memory, scheduler, interrupt, driver and fault regressions.
- Add long-running and resource-pressure tests.
- Maintain reproducible artifacts and an explicit hardware support matrix.

Verification: hosted CI for host/AArch64/ARMv7-A; QEMU boot/runtime; stress; ELF/raw images/map files/serial logs and hashes; physical-device tests for every claimed device.

## CI and release gates

Every implementation branch and pull request should run formatting, host tests, Clippy with warnings denied, AArch64 compile/link, ARMv7-A compile/link, linker/header validation, QEMU boot/runtime tests and artifact upload.

Compilation is not boot. QEMU boot is not physical hardware verification. Every report must state which layer passed.

## Branch discipline
- Work only on the dedicated Rust-kernel branch.
- Do not modify or merge main without explicit authorization.
- Do not modify migration/zig-dual-arch-foundation.
- Make small coherent commits; update roadmap and dependency map as dependencies change.
- Keep fallback paths until replacement passes CI and runtime regression.
- A milestone is complete only when implementation, tests, documentation and CI evidence exist.
