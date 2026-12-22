# Nebula Mobile Rust Kernel — Dependency Map

**Baseline:** `main` at `16b91784d0c4b12752161edeb9e9d618c36f8d82`  
**Current implementation branch:** `kernel/k2-k8-accelerated-completion`

This document describes actual code and its remaining integration boundaries. A present module does not imply that its full subsystem is complete.

## Current source layers

    Zig init and userspace foundations
                 |
          Versioned syscall ABI
                 |
        src/kernel.rs policy and lifecycle
          |        |         |
       sched     process    handles / IPC
          |        |
       architecture context and address-space tables
          |
       frame_pool / pt / pt32 / uaccess
          |
       arch traps, timer, MMU, GICv2 platform
          |
       FDT discovery and QEMU virt devices

## Current module responsibilities

| Module | Current responsibility | Remaining boundary |
|---|---|---|
| src/fdt.rs | Bounded FDT discovery for RAM banks, reserved regions, CPUs, GIC and VirtIO-MMIO | Boot currently passes only first RAM region to the allocator; GICv3 unsupported |
| src/frame.rs | Legacy bitmap allocator | Retained for compatibility and contiguous kernel stacks |
| src/frame_pool.rs | Managed RAM membership, reservations, generational owner leases and shared lease lifetime; lease metadata is held in a static 2,048-entry store | No per-zone allocation classes or full multi-bank boot mapping |
| src/pt.rs | AArch64 4 KiB descriptor helpers, map/walk/unmap/protect and EL0 permission checks | Static table storage; no dynamic table allocator |
| src/pt32.rs | ARMv7 short-descriptor small-page helpers and permission checks | Static table storage; no dynamic table allocator |
| src/uaccess.rs | Bounded pointer/range arithmetic | Architecture page walks are in arch modules; no exception fixup table |
| src/interrupt.rs | Bounded IRQ registry and deferred-work queue | Driver IRQ handlers and a dedicated worker remain |
| src/time.rs | Monotonic counter conversion and deadline queue | Deadline callbacks and scheduler wakeups remain |
| src/sched.rs | Fixed-slot priority scheduler with sleep, block, wake and accounting | No general wait queues or SMP synchronization |
| src/process.rs | Generation-tagged PID and parent-child lifecycle | Fixed scheduler slots and limited resource accounting |
| src/ipc.rs | Fixed-capacity message queue | Parent/child policy in kernel; no general blocking channels |
| src/handles.rs | Generational rights/owner/transfer/revoke table | Complete syscall integration remains |
| src/virt.rs | PL011 and GICv2 MMIO | No generic driver framework; GICv3 unsupported |
| src/virtio_blk.rs | Polling VirtIO-MMIO v1 block sector read/write | Single request queue; QEMU sector-1 write/read-back passes on both architectures |
| src/virtio.rs | VirtIO-MMIO transport discovery | Network/GPU/input are discovery only |
| src/kernel.rs | Boot, process lifecycle, syscalls, frame ownership, IRQ dispatch and timekeeping | Single CPU, constrained address spaces, no heap |
| src/arch/a64.rs | AArch64 trap, MMU, page-table operations, timer and PSCI | Fixed table templates and fixed user image window |
| src/arch/a32.rs | ARMv7 trap, short-descriptor MMU, page-table operations, timer and PSCI | Fixed table templates and fixed user image window |

## Milestone dependencies

| Milestone | Prerequisites | Current state | Unlocks |
|---|---|---|---|
| K1 | K0 | Present in main baseline | Boot and platform handoff |
| K2 | K1 | Partial: frame leases, leaf mapping ops, page-checked user copies | Dynamic VM, heap, complete address spaces |
| K3 | K1 | Partial: GICv2 registry, monotonic time, deferred queue | Device IRQs and deadline-aware scheduling |
| K4 | K2 + K3 + synchronization | Partial: fixed-slot context switch and process lifecycle | Robust process/thread services |
| K5 | K2 + K4 | Partial: ABI v1 and bounded services | Full Zig-facing kernel API |
| K6 | K1 + K2 + K3 | Partial: serial/timer/block read; others discovery only | Operational storage/network/display/input |
| K7 | K2 + K4 + K5 + K6 | Partial: W^X, leases, permission checks and handles | Complete resource isolation |
| K8 | K1–K7 | Not complete | Full integration and qualification |

K2 and K3 can progress in parallel. K4 must remain single CPU until memory, interrupt and synchronization contracts are complete. SMP is explicitly disabled.

## Latest validation evidence

Commit `9837a21aefca475c1f9e25581c1375c2de6dedd8` passed Host `51146523440`, Quality `51146523465`, ARM build/QEMU `51146523442`, and Zig userspace U1 `51146523448`.

## Critical invariants

1. A frame must not be returned while any lease or mapping still references it.
2. Page-table mutation must invalidate the affected translation before backing memory is reclaimed.
3. User mappings must not be writable and executable simultaneously.
4. User buffer copies must validate the entire range and every covered page's permissions.
5. IRQ handlers must remain bounded and nonblocking; deferred work runs outside the handler.
6. IRQ masking is not an SMP lock.
7. GIC selection follows validated FDT discovery; GICv3 remains unsupported.
8. Kernel heap and page-table allocation require rollback and exhaustion behavior.
9. Zig ABI exposes fixed-width documented contracts, never Rust internal layouts.
