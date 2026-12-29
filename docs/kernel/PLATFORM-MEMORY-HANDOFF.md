# Platform Memory Handoff

> **Historical K1/K2 design note:** The single-bank allocator and deferred K2 work described below were the earlier baseline. K2 is now integrated with managed multi-bank memory and dynamically owned page-table frames. See K2-MEMORY-MANAGEMENT.md and KERNEL-IMPLEMENTATION-ROADMAP.md for current status.

## FDT representation
The bounded FDT parser exposes up to eight RAM banks, 32 reserved regions and recognized device-MMIO regions. A region is represented by a 64-bit base and size; end calculations use checked addition. The parser includes both FDT memory-reservation-map entries and enabled reserved-memory child reg ranges.

## Boot memory classification
src/boot.rs defines explicit address ranges and region kinds: usable RAM, reserved RAM, kernel image, DTB and MMIO. The fixed-capacity map rejects conflicting inserts, records MMIO separately from RAM, and only reports a range usable when a single usable region fully contains it and no reserved/MMIO/image/DTB overlay intersects it.

## Current allocator integration
The current managed frame pool supports multiple described RAM banks, reservations, owner-bound generational leases and bounded allocation/reclamation. AArch64 and ARMv7-A page-table code uses managed table frames and address-space lifecycle operations. The implementation remains bounded by fixed-capacity registries and does not claim demand paging, memory hotplug or SMP.

## Remaining limits
Memory hotplug, per-zone allocation classes, demand paging, growable stacks and SMP-safe allocator locking remain future work.
