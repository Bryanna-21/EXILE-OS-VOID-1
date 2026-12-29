# Nebula Mobile Rust Kernel — Dependency Map

**Status:** Updated for the K8 input-recovery continuation branch. Use the current PR head and workflow runs for live validation.

This document describes implemented code and its remaining integration boundaries. A present module does not imply that every future feature in that subsystem is complete.

## Current source layers

    Zig init, supervisor and userspace foundations
                    |
             Versioned syscall ABI v1
                    |
       src/kernel.rs policy, scheduling and lifecycle
          |          |          |          |
       sched      process    interrupts   time/deadlines
          |          |          |          |
       address spaces / page tables / frame leases
                    |
       arch traps, timer, MMU, GICv2 platform
                    |
       FDT discovery and kernel-owned QEMU VirtIO drivers

## Current module responsibilities

| Module | Current responsibility | Remaining boundary |
|---|---|---|
| src/fdt.rs | Bounded FDT discovery for RAM banks, reserved regions, CPUs, GIC, PL011 and VirtIO-MMIO | GICv3 unsupported; secondary CPUs remain parked |
| src/frame_pool.rs | Managed RAM membership, bank/reservation handling, generational owner leases and shared lease lifetime | Fixed-capacity allocation policy; no per-zone allocator |
| src/address_space.rs, address_space_a32.rs, address_space_a64.rs | Managed address-space lifecycle, page-table frames, checked map/unmap/protect and reclamation | Bounded registries; no demand paging |
| src/uaccess.rs and arch copy-fixup paths | Bounded pointer validation and recoverable user copy | Fixups are narrow, not a general kernel exception table |
| src/interrupt.rs, src/time.rs | Bounded IRQ registry, monotonic time, deadlines and deferred work | GICv3 and SMP-safe locking unsupported |
| src/sched.rs, src/process.rs | Fixed-slot scheduler, generation-tagged process identity, blocking/wakeup and parent/child lifecycle | Single-core and bounded process/thread capacity |
| src/ipc.rs, src/handles.rs | Bounded parent/child IPC and owner/rights/generation-checked capabilities | Arbitrary channels and arbitrary user-minted capabilities unsupported |
| src/virtio_blk.rs | VirtIO-MMIO v1 sector I/O, reset and bounded timeout recovery | Serialized polling queue; no negotiated flush |
| src/virtio_net.rs | DHCP, bounded RX/TX, capability-checked Ethernet frame I/O and timeout recovery | Deterministic network timeout injection and physical NIC support outstanding |
| src/virtio_gpu.rs | Kernel-owned 2D resource/scanout, compositor presentation and bounded timeout recovery | 3D, multi-display, hotplug and physical panel support outstanding |
| src/virtio_input.rs | Separate keyboard/pointer queues, validated events and per-device reset/rebuild recovery | Deterministic input fault injection, interrupt-driven queues and physical input support outstanding |
| src/drivers/framework.rs | Bounded driver/device registries, matching, generation-tagged handles, MMIO/IRQ claims and lifecycle transitions | Generic async callbacks and full physical hot-remove policy |
| src/kernel.rs | Boot, process/address-space lifecycle, syscalls, capabilities, driver binding, recovery and deferred worker | Single CPU; bounded worker/queues; 100-Hz scheduler preemption |

## Milestone dependencies

| Milestone | Prerequisites | Current state | Unlocks |
|---|---|---|---|
| K1 | K0 | Present in main | Boot/platform handoff |
| K2 | K1 | Complete and merged | Managed VM/address-space lifecycle |
| K3 | K1 | Complete for supported GICv2 QEMU virt | Device IRQ integration and deadline-aware wakeups |
| K4 | K2 + K3 + synchronization | Partially implemented; bounded blocking/wakeup and process lifecycle integrated | Broader process/thread services |
| K5 | K2 + K4 | ABI v1 process, file, IPC, capability and device operations | Wider Zig-facing kernel API |
| K6 | K1 + K2 + K3 | Storage and bounded VirtIO block/network/GPU/input drivers integrated | Broader asynchronous/physical device support |
| K7 | K2 + K4 + K5 + K6 | Capability enforcement and software DMA/resource policy implemented | Stronger resource isolation and IOMMU integration |
| K8 | K1–K7 | Partially qualified: filesystem persistence, DHCP/ARP/DNS, GPU presentation, input delivery, supervisor lifecycle and device recovery paths | Full integration and release qualification |

## Critical invariants

1. A frame must not be returned while any lease or mapping still references it.
2. Page-table mutation must invalidate the affected translation before backing memory is reclaimed.
3. User mappings must not be writable and executable simultaneously.
4. User buffer copies must validate the entire range and every covered page's permissions.
5. IRQ handlers remain bounded and nonblocking; deferred callbacks execute outside IRQ context.
6. Device DMA mappings are revoked only after the device has acknowledged transport reset.
7. IRQ masking is not an SMP lock.
8. GIC selection follows validated FDT discovery; GICv3 remains unsupported.
9. Kernel heap and page-table allocation require rollback and explicit exhaustion behavior.
10. Zig ABI exposes fixed-width documented contracts, never Rust internal layouts.
