> **Historical R6 implementation snapshot:** This report predates the later K7/K8 integration of capability syscalls, supervisor spawn/wait/IPC qualification and persistent filesystem support. Current status is in PROCESS-ABI.md, K8-INTEGRATION-AND-QUALIFICATION.md and RELEASE-READINESS.md.

# R6 Process Management

**Status: foundation implemented; kernel integration and end-to-end acceptance outstanding.**

## Implemented in this branch
- Added a bounded, allocation-free process registry (src/process.rs).
- Process identities combine a slot with a generation so stale PIDs are rejected after reap/reuse.
- The live kernel allocates generation-tagged registry PIDs for user processes and synchronizes runnable, running, blocked and exited transitions with scheduler state.
- Parent-child wait/reap is checked against the registry; reaping releases the process image and revokes handles owned by that PID.
- Resource counters track loaded user-image pages, owned handles and scheduler-accounted CPU ticks.
- Added tests for lifecycle transitions, parent authorization, stale PID rejection, capacity and accounting.
- The QEMU self-test now starts two independent copies of the embedded Zig init ELF before waiting for either, then requires both to exit successfully. Current-head QEMU evidence is pending CI.

## Not yet complete
- Scheduler slots still own execution contexts and architecture-specific address-space selection; the process registry owns user-process identity, lifecycle state and bounded accounting, rather than replacing the scheduler.
- The two-ELF QEMU acceptance probe has been added but must pass on both AArch64 and ARMv7-A before this gate is accepted.
- The handle table is connected to process-reap cleanup, but handle creation/close/transfer syscalls and live subsystem-object registration are not implemented.
- General multi-page VM and process-backed service state are not complete.

## Acceptance evidence
Do not mark R6 complete from compilation or host tests. Required evidence is current-head hosted AArch64 and ARMv7-A builds, QEMU logs showing at least two separately loaded Zig ELF processes executing concurrently, parent wait/reap, address-space separation probes, resource exhaustion rollback and post-exit frame reclamation.
