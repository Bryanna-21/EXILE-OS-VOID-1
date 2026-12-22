# Platform Memory Handoff

## FDT representation
The bounded FDT parser exposes up to eight RAM banks, 32 reserved regions and 16 recognized device-MMIO regions (GICv2 distributor/CPU interface, PL011 and virtio-mmio). A region is represented by a 64-bit base and size; end calculations use checked addition. The parser includes both FDT memory-reservation-map entries and enabled `/reserved-memory` child `reg` ranges.

## Boot memory classification
`src/boot.rs` defines explicit address ranges and region kinds: usable RAM, reserved RAM, kernel image, DTB and MMIO. The fixed-capacity map rejects conflicting inserts, records MMIO separately from RAM, and only reports a range usable when a single usable region fully contains it and no reserved/MMIO/image/DTB overlay intersects it.

## Current allocator integration
The current frame allocator is a bitmap over one contiguous range. The boot path:
1. Aligns the first allocatable address above the linked image.
2. Uses the currently supported single RAM bank only.
3. Reserves the DTB and every FDT reserved region.
4. Reserves the fixed userspace ELF virtual window as before.
5. Rejects multiple RAM banks rather than merging gaps or silently dropping banks.

MMIO is not passed to the RAM allocator. The static QEMU map remains architecture-specific; unsupported device nodes are not claimed as initialized.

## Deferred to K2
Multi-bank allocator zones, ownership metadata, dynamic page-table allocation, memory hotplug and general map/unmap/protect remain K2 work. The current reservation interface is conservative but does not yet provide ownership tokens or transactional reclamation.
