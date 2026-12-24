# K3 — Interrupt and Timer Subsystem

**Implementation commit:** `7b9fd6145f3fb4d739ae49359919ddaee804ee15`

## Implemented

- The supported QEMU virt controller is GICv2. The kernel acknowledges interrupts and completes them with EOI, validates implemented SPI ranges, routes SPIs to the boot CPU, and exposes checked enable/disable operations.
- A bounded interrupt registry supports registration, duplicate rejection, enable/disable, dispatch, unregister, and spurious/unhandled classification.
- Architectural counter samples are converted to monotonic nanoseconds with frequency-aware fractional-tick preservation and single-wrap handling.
- The 32-entry deadline queue supports generation-tagged schedule/cancel, ordered polling expiry, and callback deadlines. Cancellation is valid while a deadline remains pending; after callback transfer to deferred work, its timer ID is stale and the callback is committed.
- The architectural timer is reprogrammed to the earlier of the next 100-Hz scheduler tick and the next future deadline. Delayed timer interrupts catch up scheduler tick accounting without replaying one interrupt per missed tick.
- Callback deadlines are moved to the deferred queue from timer interrupt context; callbacks never execute inside the IRQ handler.
- The 32-entry deferred-work queue is serviced by a dedicated kernel worker. The worker drains bounded batches of four, blocks when empty, and is woken on enqueue. Its priority is equal to the kernel supervisor's priority so normal scheduler round-robin applies.
- Generation-tagged scheduler slots prevent an expired wakeup from waking a different thread after slot reuse.
- The public kernel APIs cover IRQ registration, deferred work, monotonic time, pollable deadlines, callback deadlines, cancellation, and generation-safe thread wakeups.
- ARMv7-A bootstrap stack storage is 256 KiB while the original 1 MiB image-size linker limit is preserved.

## Explicit platform and policy boundaries

- GICv3 remains unsupported by FDT/platform initialization. K3 is qualified for the currently supported GICv2 QEMU virt platform; this is not a claim of GICv3 support.
- Device-specific IRQ handlers will be registered as operational storage/network/display/input drivers are completed under K6.
- FIQ policy, interrupt affinity, nested interrupt policy, and SMP-safe controller locking are not implemented. SMP remains disabled; IRQ masking is only single-CPU serialization.
- The scheduler retains its 100-Hz preemption tick. Deadline timers provide higher-resolution callback and wakeup timing, but do not yet replace fixed-tick preemption.
- Deadline and deferred-work capacities are each 32. Callbacks must be bounded and nonblocking; an already-dispatched callback cannot be cancelled.

## Validation

Validated implementation commit: `7b9fd6145f3fb4d739ae49359919ddaee804ee15`.

- Host checks — run **51538085532**: formatting, host tests, and Clippy passed.
- Quality — run **51538085684**: Zig/Rust formatting and host test suites passed.
- Zig userspace U1 — run **51538085529**: AArch64 and ARMv7-A userspace, ABI, ELF and integration checks passed.
- ARM build and QEMU — run **51538085523**: both architecture builds, deterministic system bundles, both default boots, and the complete QEMU acceptance matrix passed.
- The live kernel self-test verifies GICv2 SPI registration/unregistration, deferred-work worker execution, tagged deadline polling, callback expiry/cancellation, and generation-safe wakeup of a blocked thread.
- The QEMU matrix passed **15/15 configurations**, with **48 passed and 0 failed** in every configuration. It covers both architectures, multiple CPU models, 64/65-MiB and 65,540-KiB partial-memory cases, 1-GiB and 2-GiB RAM, and multi-vCPU/virtualization configurations. SMP execution remains parked.

**Status:** K3 is complete for the supported GICv2 QEMU platform. GICv3 and SMP remain explicit unsupported platform extensions; K3 does not claim physical-device qualification.
