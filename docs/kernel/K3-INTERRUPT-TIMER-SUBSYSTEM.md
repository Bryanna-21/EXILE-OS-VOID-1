# K3 — Interrupt and Timer Subsystem

## Implemented

- The existing QEMU GICv2 path acknowledges interrupts and completes them with EOI.
- GICv2 now exposes checked shared-peripheral interrupt enable/disable operations, including implemented-range validation and boot-CPU routing.
- A bounded interrupt registry supports registration, enable/disable, dispatch, unregister and spurious/unhandled classification.
- The architectural counter is converted to monotonic nanoseconds by a frequency-aware timekeeper that preserves fractional ticks and handles a single counter wrap between samples.
- A bounded deadline queue supports schedule, cancel, next-deadline query and ordered expiry retrieval.
- A bounded deferred-work queue supports enqueue and budgeted execution. Kernel IRQ registration and deferred-work APIs are wired into the kernel; idle execution drains a bounded amount of queued work.

## Limitations

- QEMU currently selects GICv2. GICv3 remains explicitly unsupported by FDT/platform initialization.
- Device-specific IRQ handlers are not yet registered by operational storage/network/display drivers.
- Deadline expiry is exposed as a queue operation but is not yet a complete callback-driven timer service with automatic scheduler wakeups and cancellation semantics.
- Timer ticks still drive the existing fixed-tick scheduler; deadline programming and high-resolution preemption are not integrated.
- Deferred work is drained from the idle path; a dedicated worker and starvation guarantees are not yet implemented.
- FIQ policy, interrupt affinity, nested interrupt policy and SMP-safe controller locking are not implemented.

## Validation

Host tests cover registration/dispatch, invalid and spurious identifiers, bounded deferred work, monotonic conversion, counter wrap, deadline ordering/cancellation and capacity. The GICv2/timer boot regression passed in QEMU run `51146523442` on commit `9837a21aefca475c1f9e25581c1375c2de6dedd8`.

**Status:** Partially implemented; GICv2 timer operation exists, but K3 is not complete.
