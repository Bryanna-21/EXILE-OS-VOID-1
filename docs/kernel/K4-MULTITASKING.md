# K4 — Multitasking and Synchronization

## Existing implementation

- AArch64 and ARMv7-A architecture exception/context code performs context save and restore.
- The fixed-slot scheduler supports priority selection, round-robin among equal priorities, sleeping deadlines, blocked state, explicit wakeup, priority updates and saturating accounting.
- Kernel stacks are allocated from the frame pool and reused only after a thread slot is dead.
- Process IDs are generation-tagged; process parent/child state, exit outcomes, wait/reap and cleanup are integrated with user ELF page reclamation and handle revocation.
- User processes receive separate managed address spaces and private ELF image pages.

## K4 synchronization foundation added

- Allocation-free bounded FIFO wait queues carry scheduler slot and generation identities.
- Wait queues reject duplicate waiters, invalid identities and capacity overflow; cancellation removes only an exact generation-tagged waiter.
- Kernel mutex state supports immediate acquisition, FIFO waiter enqueue, owner validation and ownership handoff before wakeup.
- A bounded lock-order tracker detects recursive acquisition, rank inversion, out-of-order release and tracking overflow.
- Scheduler APIs expose generation-tagged thread identities and reject stale wakeups after slot reuse.
- Host unit tests cover queue ordering/capacity/cancellation, mutex handoff/ownership and lock-order diagnostics.

## Remaining K4 integration work

- Wire wait queues into blocking IPC receive and parent/child wait syscalls, including wakeup on message arrival and child exit.
- Ensure thread exit/fault/reap removes all outstanding wait registrations and mutex ownership.
- Add kernel-level contention, cancellation, timeout and process/thread lifecycle stress tests on AArch64 and ARMv7-A.
- Unify thread object, kernel stack and synchronization cleanup under an explicit resource-lifecycle owner.
- SMP remains disabled. These primitives are state machines serialized by the existing IRQ-masked single-CPU critical section; they are not SMP spinlocks.

## Validation

The K4 branch must pass host formatting/tests/Clippy, both architecture builds, Zig userspace checks, and the QEMU process/runtime acceptance matrix. The new host tests are part of the normal host test suite.

**Status:** K4 synchronization foundation implemented; syscall integration and full kernel qualification remain outstanding. This milestone is not complete.
