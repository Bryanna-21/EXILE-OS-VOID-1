# R6 Process Management

**Status: foundation implemented; kernel integration and end-to-end acceptance outstanding.**

## Implemented in this branch
- Added a bounded, allocation-free process registry (src/process.rs).
- Process identities combine a slot with a generation so stale PIDs are rejected after reap/reuse.
- The registry models construction, runnable, running, blocked, exited and reaped states.
- Parent-child ownership is checked by wait and reap operations.
- Resource counters are represented for user pages, handles and CPU ticks.
- Added tests for lifecycle transitions, parent authorization, stale PID rejection, capacity and accounting.

## Not yet complete
- The live scheduler and trap path still use the existing thread-slot metadata arrays in src/kernel.rs; the new registry is not yet authoritative there.
- Multiple independent process execution exists only in the current fixed-image model; R6 has not yet demonstrated independently loaded Zig ELF processes under contention.
- Kernel-side exit/reap cleanup still needs to be unified with the new registry and handle table.
- General multi-page VM, resource-handle syscalls, and process-backed service state are not complete.

## Acceptance evidence
Do not mark R6 complete from compilation or host tests. Required evidence is current-head hosted AArch64 and ARMv7-A builds, QEMU logs showing at least two separately loaded Zig ELF processes executing concurrently, parent wait/reap, address-space separation probes, resource exhaustion rollback and post-exit frame reclamation.
