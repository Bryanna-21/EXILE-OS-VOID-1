# Per-CPU Foundation

K1 introduces a cache-line-aligned `PerCpu` record containing logical ID, hardware ID, online state, boot-CPU identity, current-thread slot and interrupt nesting depth.

CPU0 is represented as online and boot CPU using the architecture's MPIDR hardware identifier. Secondary hardware IDs are read from FDT CPU-node `reg` properties and represented as offline records. Duplicate IDs and incomplete CPU-node identifiers are rejected. `SMP_ENABLED` is a compile-time false invariant for this milestone.

## Secondary startup contract (not activated)
A future secondary startup path must provide a unique hardware ID, private stack and per-CPU pointer; establish architecture control state and local interrupt/timer state; publish online state with release ordering; and wait for synchronization primitives and scheduler/IRQ routing to be ready. The boot CPU must not schedule a secondary before that publication is observed with acquire ordering.

## Safety boundary
The existing kernel still uses single-CPU IRQ masking as mutual exclusion. A multi-CPU QEMU run is not evidence of SMP: the kernel continues to leave secondary cores parked. SMP remains disabled until K2/K3/K4 synchronization, memory ownership, per-CPU interrupt and scheduler prerequisites are implemented and tested.
