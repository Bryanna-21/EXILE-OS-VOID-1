# K6 — Driver Framework and Devices

## Generic driver lifecycle

The kernel has a bounded, allocation-free driver registry in src/drivers/framework.rs:
- Up to 8 registered driver descriptors and 16 discovered devices.
- Vendor/device matching with an explicit wildcard-vendor option.
- Generation-tagged device handles; removed slots can be reused without reviving stale handles.
- Discovered, bound, probing, active, failed, removing and removed lifecycle states.
- Explicit probe success/failure and two-phase removal transitions.
- MMIO range validation, overlap rejection and IRQ resource collision checks.

The registry owns metadata and resource claims. Hardware-specific drivers retain queue and DMA ownership in the kernel.

## Live QEMU driver integration

- VirtIO block is bound through the registry and provides sector reads/writes. The boot path mounts supported existing NebulaFS v1 or FAT32 media through NebulaVfs and exposes bounded process-owned file operations.
- VirtIO network is bound through the registry; QEMU qualification covers DHCP discovery, capability-checked Ethernet frame TX/RX and a gateway ARP round trip. A bounded DNS-over-UDP transaction is also tested.
- VirtIO GPU is bound through the registry and provides 2D scanout. The Zig compositor submits a bounded logical frame through ABI v1 syscall 31.
- VirtIO keyboard/pointer devices are bound through the registry and deliver bounded events to Zig init through ABI v1 syscall 27.
- The K8 branch adds checked reset and bounded timeout recovery for network/block, deterministic GPU timeout recovery, and independent bounded input queue-fault recovery. Input fault injection remains a qualification gap.

These are QEMU VirtIO paths, not physical-device readiness. The software DMA domain is not an IOMMU.

## Remaining K6/K8 work

- Replace serialized polling requests with bounded asynchronous or interrupt-driven queues where justified.
- Negotiate and implement flush/durability semantics; current VirtIO block does not negotiate VIRTIO_BLK_F_FLUSH.
- Add broader transport fault injection, service notification and controlled recovery/removal behavior.
- Qualify physical device drivers, cache coherency and SoC-specific resource policy.
- Expand beyond the bounded single-core QEMU platform; SMP remains disabled.

## Validation

Current-head host, quality, Zig userspace and ARM/QEMU workflows are the acceptance gates. The historical K6 implementation head ca000f43ace8e6f7a95b5024bad95de246d80f55 passed its listed workflows, but that evidence is not a substitute for current-head checks.

**Status:** K6 storage/driver work is integrated; K8 hardware integration is partially qualified. No production or physical-device claim is made.
