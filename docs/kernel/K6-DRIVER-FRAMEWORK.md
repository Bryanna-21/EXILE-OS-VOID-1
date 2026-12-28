# K6 — Driver Framework and Devices

## Generic driver lifecycle

The kernel now has a bounded, allocation-free driver registry in `src/drivers/framework.rs`:

- Up to 8 registered driver descriptors and 16 discovered devices.
- Vendor/device matching with an explicit wildcard-vendor option.
- Generation-tagged device handles; a removed slot can be reused without making an old handle valid again.
- Device lifecycle states: discovered, bound, probing, active, failed, removing and removed.
- Explicit probe success/failure and two-phase removal transitions.
- MMIO range validation and overlap rejection.
- IRQ resource collision checks. Shared IRQ claims are accepted only when both devices explicitly opt in.
- Deterministic errors for capacity exhaustion, stale handles, invalid transitions, unmatched devices and conflicting resources.

The registry owns metadata and resource claims. It does not pretend to own the hardware-specific driver implementation or DMA mapping.

## Live QEMU block-driver integration

- Boot registers a VirtIO-MMIO block driver descriptor.
- Every validated VirtIO-MMIO device is recorded with its MMIO window and optional IRQ claim.
- The block device is matched, bound and transitioned through probing.
- A successful `virtio_blk::initialize` moves the device to active; initialization failure records a failed probe.
- Network, GPU and input now have live QEMU drivers: the network path qualifies DHCP TX/RX, the GPU path qualifies 2D scanout, and VirtIO keyboard/pointer devices deliver bounded input events to Zig userspace through ABI v1 syscall 27. These QEMU paths do not imply physical-device readiness.
- Existing sector-0 read and sector-1 write/read-back checks remain intact on AArch64 and ARMv7-A.

## Storage and VFS foundation

PR #28 added the shared block-device contract, bounded borrowed RAM disk, NebulaFS v1 and fixed-capacity VFS descriptor layer. These are host-testable foundations. The production VirtIO path still uses a serialized, polling single-request queue; the filesystem is not yet mounted as the running root filesystem and is not exposed through file syscalls.

## Remaining K6 work

- Replace the single polling request with a bounded asynchronous or interrupt-driven request queue.
- Add explicit DMA mapping/bounce-buffer ownership and cache-maintenance policy; current QEMU block DMA uses static identity-mapped kernel buffers.
- Add driver callbacks and controlled resource release for real device removal/recovery.
- Mount a persistent filesystem through a production VirtIO block adapter and expose process-owned file descriptors through a versioned syscall ABI.
- Implement general network packet APIs/sockets and userspace display submission/composition. Expand the bounded VirtIO input path with interrupt-driven queues, hotplug/recovery and physical touchscreen/button drivers. Physical-device support remains outstanding.

## Validation

Host tests cover matching, lifecycle transitions, stale device handles, MMIO overlap, IRQ conflicts/shared-IRQ opt-in, unmatched devices and bounded registry exhaustion. On implementation head `ca000f43ace8e6f7a95b5024bad95de246d80f55`, Host checks, Quality, Zig userspace U1 (ARMv7 and AArch64), both architecture builds, both QEMU boot self-tests and the QEMU acceptance matrix all passed (PR workflow runs 51560397642, 51560397641, 51560397638 and 51560397656).

**Status:** K6 remains partially implemented. The generic registry and live VirtIO block binding are implemented here; the remaining items above are not claimed complete.
