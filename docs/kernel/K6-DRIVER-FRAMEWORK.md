# K6 — Driver Framework and Devices

## Operational QEMU paths

- PL011 serial is used for kernel logging and Zig init output.
- GICv2 and the architectural timer deliver the current scheduler tick.
- VirtIO-MMIO block initialization and polling sector reads are exercised by the existing QEMU boot test.
- The block module also contains a bounded single-request sector write path and the syscall ABI has a sector-write entry. Write persistence is not yet claimed as QEMU-validated.

## Discovery-only paths

- VirtIO network, GPU and input devices are identified from VirtIO-MMIO transport registers. There are no packet TX/RX queues, display presentation path or userspace input delivery yet.

## Missing framework functionality

There is not yet a generic driver model with lifecycle, matching, resource ownership, interrupt registration, DMA mapping/bounce buffers, recovery or device removal. Block I/O is a polling single-queue implementation, not an interrupt-driven request subsystem. There is no mounted filesystem or persistence service.

## Validation

QEMU serial, GIC/timer and block-sector read tests are the current operational evidence. Block writes require a write/read-back regression. Network, GPU and input remain discovery-only and must not be advertised as operational.

**Status:** Partially implemented; selected QEMU devices work, but K6 is not complete.
