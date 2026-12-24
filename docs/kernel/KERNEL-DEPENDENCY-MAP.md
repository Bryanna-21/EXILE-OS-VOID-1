# Nebula Mobile Rust Kernel — Dependency Map

**Verified main baseline:** `e92007243ea143f8804031dc5786e9347876302a`  
**Current implementation branch:** `kernel/k3-deadline-timer-integration`

This document describes implemented code and its remaining integration boundaries. A present module does not imply that every future feature in that subsystem is complete.

## Current source layers

    Zig init and userspace foundations
                 |
          Versioned syscall ABI
                 |
        src/kernel.rs policy, scheduling and lifecycle
          |        |          |          |
       sched     process   interrupts    time/deadlines
          |        |          |          |
       address spaces / page tables / frame leases
          |
       arch traps, timer, MMU, GICv2 platform
          |
       FDT discovery and QEMU virt devices

## Current module responsibilities

| Module | Current responsibility | Remaining boundary |
|---|---|---|
| src/fdt.rs | Bounded FDT discovery for RAM banks, reserved regions, CPUs, GIC and VirtIO-MMIO | GICv3 is classified unsupported; secondary CPUs remain parked |
| src/frame.rs | Legacy bitmap allocator and contiguous kernel-stack support | Retained for compatibility where the managed pool is not used |
| src/frame_pool.rs | Managed RAM membership, bank/reservation handling, generational owner leases and shared lease lifetime | No per-zone allocation classes |
| src/pt.rs | AArch64 4-KiB descriptor helpers, managed page-table walk/map/unmap/protect and permission checks | Bounded mapping/table registries; no demand paging |
| src/pt32.rs | ARMv7 short-descriptor small-page helpers, managed walk/map/unmap/protect and permission checks | Bounded mapping/table registries; no demand paging |
| src/uaccess.rs | Bounded pointer/range arithmetic | Architecture copy-fixup paths enforce recoverable user-copy faults |
| src/interrupt.rs | Bounded IRQ registry and 32-entry deferred-work queue | Device-specific handlers are registered as K6 drivers become operational |
| src/time.rs | Monotonic counter conversion and 32-entry generational deadline queue, including callback deadlines | Callback execution is bounded and committed once transferred to deferred work |
| src/sched.rs | Fixed-slot priority scheduler, sleep/block/wake, tick catch-up and generation-safe slot identity | No general wait queues or SMP synchronization |
| src/process.rs | Generation-tagged PID and parent-child lifecycle | Fixed scheduler slots and bounded resource accounting |
| src/ipc.rs | Fixed-capacity message queue | Parent/child policy in kernel; no general blocking channels |
| src/handles.rs | Generational rights/owner/transfer/revoke table | Complete capability syscall integration remains |
| src/virt.rs | PL011 and GICv2 MMIO, checked SPI operations | GICv3 unsupported; no generic driver framework |
| src/virtio_blk.rs | VirtIO-MMIO v1 block sector read/write; bound through the K6 driver registry at boot | Serialized single request queue; static identity-mapped DMA buffers; no request queue or DMA mapper |
| src/virtio.rs | VirtIO-MMIO transport discovery; discovered devices are registered with the K6 device registry | Network/GPU/input remain discovery-only |
| src/drivers/framework.rs | Bounded driver/device registries, matching, generation-tagged handles, MMIO/IRQ resource claims and lifecycle transitions | Driver callbacks, DMA ownership and full hot-remove/recovery remain outstanding |\n| src/kernel.rs | Boot, address-space/process lifecycle, syscalls, frame ownership, K6 VirtIO block driver binding, GICv2 IRQ dispatch, timer programming, deadline service and deferred worker | Single CPU, bounded worker/queues, 100-Hz scheduler preemption |
| src/arch/a64.rs | AArch64 trap, MMU, page-table operations, timer and PSCI | GICv3 platform support and SMP remain disabled |
| src/arch/a32.rs | ARMv7 trap, short-descriptor MMU, page-table operations, timer and PSCI | GICv3 platform support and SMP remain disabled |

## Milestone dependencies

| Milestone | Prerequisites | Current state | Unlocks |
|---|---|---|---|
| K1 | K0 | Present in main baseline | Boot and platform handoff |
| K2 | K1 | Complete and merged | Managed VM, heap, address-space lifecycle |
| K3 | K1 | Complete for supported GICv2 QEMU virt platform | Device IRQ integration and deadline-aware wakeups |
| K4 | K2 + K3 + synchronization | Partial: fixed-slot context switch, sleep/block/wake and process lifecycle | Robust process/thread services |
| K5 | K2 + K4 | Partial: ABI v1 and bounded services | Full Zig-facing kernel API |
| K6 | K1 + K2 + K3 | Partial: serial/timer/block I/O; network/GPU/input discovery only | Operational storage/network/display/input |
| K7 | K2 + K4 + K5 + K6 | Partial: W^X, leases, permission checks and handles | Complete resource isolation |
| K8 | K1–K7 | Not complete | Full integration and qualification |

K2 and K3 are complete for the currently supported baseline. K4 is the next kernel milestone. SMP remains explicitly disabled.

## Latest validation evidence

K3 implementation commit `7b9fd6145f3fb4d739ae49359919ddaee804ee15` passed:
- Host checks: run **51538085532**
- Quality: run **51538085684**
- ARM build and QEMU: run **51538085523**
- Zig userspace U1: run **51538085529**

The QEMU acceptance matrix passed 15/15 configurations, with 48/48 self-tests in each configuration.

## Critical invariants

1. A frame must not be returned while any lease or mapping still references it.
2. Page-table mutation must invalidate the affected translation before backing memory is reclaimed.
3. User mappings must not be writable and executable simultaneously.
4. User buffer copies must validate the entire range and every covered page's permissions.
5. IRQ handlers remain bounded and nonblocking; deferred callbacks execute on the dedicated worker outside IRQ context and outside the queue lock.
6. Deferred callbacks must be bounded. A callback cannot be cancelled after transfer to the deferred queue.
7. IRQ masking is not an SMP lock.
8. GIC selection follows validated FDT discovery; GICv3 remains unsupported.
9. Kernel heap and page-table allocation require rollback and explicit exhaustion behavior.
10. Zig ABI exposes fixed-width documented contracts, never Rust internal layouts.
