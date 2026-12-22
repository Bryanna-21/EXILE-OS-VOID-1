# K4 — Multitasking and Synchronization

## Existing and extended implementation

- Architecture exception/context code performs AArch64 and ARMv7-A context save/restore.
- The fixed-slot scheduler supports priority selection, round-robin among equal priorities, sleeping deadlines, blocked state, explicit wakeup, priority updates and saturating accounting.
- Kernel stacks are allocated from the frame pool and reused only after a thread slot is dead.
- Process IDs are generation-tagged; process parent/child state, exit outcomes, wait/reap and cleanup are integrated with user ELF page reclamation and handle revocation.
- User processes receive separate per-slot translation tables and private ELF image pages within the supported fixed window.

## Limitations

- Thread slots and page-table storage remain fixed-capacity.
- There are no general mutexes, wait queues, lock-order diagnostics or SMP spinlocks.
- The new blocked/wake scheduler primitive is not yet wired into blocking IPC or wait-child syscalls.
- Parent wait currently uses the existing polling result semantics rather than a fully blocking wait queue.
- Kernel thread object and stack ownership are not yet unified under one reference-counted process resource object.
- SMP remains disabled; IRQ masking is only mutual exclusion under the single-CPU model.

## Validation

Existing QEMU process spawn/exit/reap and timer-preemption regressions remain required. New scheduler state tests cover blocking, wakeup, priority updates and saturating tick accounting. Host tests passed in run `51146523440`; the dual-architecture process/runtime QEMU acceptance matrix passed in run `51146523442`.

**Status:** Partially implemented; not a complete general multitasking or synchronization subsystem.
