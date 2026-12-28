# K7 — Process-bound driver sandbox policy

## Implemented software policy

`src/drivers/sandbox.rs` adds a bounded, allocation-free driver sandbox
registry. An assignment binds one nonzero process ID to one active, generation-
tagged device handle. A process cannot acquire a second assignment, and one
device cannot be assigned to multiple processes through this registry.

Every resource operation is mediated against the underlying driver registry:

- MMIO authorization is restricted to the assigned device's claimed subrange.
- IRQ authorization is restricted to the assigned device's claimed IRQ.
- DMA mappings are process/device-bound, bounded, generation-tagged, and
  direction checked (device read versus device write).
- Detaching a process revokes all DMA mappings for its assignment and
  invalidates the old sandbox handle.
- Stale, unassigned, wrong-process, out-of-range and wrong-direction requests
  fail closed.

The sandbox policy is host-testable and is exported as
`drivers::sandbox::DriverSandbox`.

## Explicit limits

This is a software mediation and descriptor-construction boundary. It does not
restrict a physical bus-mastering device that ignores the descriptor list.
The QEMU virt baseline used by this repository does not currently expose a
configured IOMMU path, so hardware-enforced DMA isolation is not claimed.

The existing VirtIO block implementation still executes as trusted kernel
code. The new policy object is not yet connected to a complete user-mode
driver launch, MMIO proxy syscall, interrupt-delivery, and device-recovery
runtime. It must not be described as an isolated user-mode driver framework.

## Validation

Host tests cover active-device-only attachment, unique process/device
assignment, MMIO subrange and IRQ authorization, DMA bounds and direction,
wrong-process rejection, detach cleanup, and stale-handle/mapping rejection.

K7 remains partially qualified until an IOMMU-backed DMA path and an actual
isolated driver execution model are implemented and tested on supported
hardware. Software-only QEMU tests cannot close that hardware qualification
gate.
