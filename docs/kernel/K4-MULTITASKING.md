# K4 — Multitasking and Synchronization

## Existing implementation

- AArch64 and ARMv7-A architecture exception/context code performs context save and restore.
- The fixed-slot scheduler supports priority selection, round-robin among equal priorities, sleeping deadlines, blocked state, explicit wakeup, priority updates and saturating accounting.
- Kernel stacks are allocated from the frame pool and reused only after a thread slot is dead.
- Process IDs are generation-tagged; process parent/child state, exit outcomes, wait/reap and cleanup are integrated with user ELF page reclamation and handle revocation.
- User processes receive separate managed address spaces and private ELF image pages.

## K4 synchronization and blocking syscall integration

- Allocation-free bounded FIFO wait queues carry scheduler slot and generation identities.
- Wait queues reject duplicate waiters, invalid identities and capacity overflow; cancellation removes only an exact generation-tagged waiter.
- Kernel mutex state supports immediate acquisition, FIFO waiter enqueue, owner validation and ownership handoff before wakeup.
- A bounded lock-order tracker detects recursive acquisition, rank inversion, out-of-order release and tracking overflow.
- Scheduler APIs expose generation-tagged thread identities and reject stale wakeups after slot reuse.
- SYS_RECV now blocks the receiving process when its queue is empty. A related sender enqueues the message, wakes the exact receiver generation and rewinds the saved trap frame so the syscall retries and consumes the queued message.
- SYS_WAIT now blocks the parent while its direct child remains live. Child exit or fault transitions the process registry to Exited, wakes the exact waiting parent and retries the wait syscall so the parent reaps the child and receives the encoded outcome.
- Both AArch64 and ARMv7-A trap frames support retrying the blocked syscall. The saved frame remains on the blocked thread's kernel stack until resumed.
- Exit, fault, reap and test-reap paths clear per-slot IPC and child-wait registrations and saved frame pointers.
- Host unit tests cover queue ordering/capacity/cancellation, mutex handoff/ownership and lock-order diagnostics.

## Concurrency and lifecycle constraints

- Wait registration, queue insertion and scheduler blocking happen in one IRQ-masked critical section, preventing lost wakeups between checking the condition and sleeping.
- Wakeups are generation checked; a recycled scheduler slot cannot inherit an old IPC or child-exit notification.
- SMP remains disabled. These are bounded state machines serialized by the existing IRQ-masked single-CPU critical section; they are not SMP spinlocks.
- The existing syscall numbers and message layout remain unchanged. SYS_WAIT preserves its existing PID argument and encoded exit-result contract; SYS_RECV preserves its existing destination-buffer layout.

## Remaining K4 integration work

- Add kernel-level IPC contention, blocked-receiver cancellation and child-exit/fault wakeup tests; K8 adds a 16-cycle parent/child IPC process lifecycle regression with frame-count restoration on both architectures, but broader lifecycle stress remains.
- Unify thread object, kernel stack and synchronization cleanup under an explicit resource-lifecycle owner.
- Complete full host formatting/tests/Clippy, both architecture builds, Zig userspace checks, and the QEMU process/runtime acceptance matrix.

**Status:** Blocking IPC receive and parent/child wait are implemented on both architectures. K8 now covers bounded repeated IPC process teardown and frame reclamation; K4 remains incomplete pending contention/cancellation/fault-wakeup coverage and unified lifecycle ownership.
