# K12 — Process, memory, IPC and service stress qualification

**Scope:** deterministic bounded-resource churn against the current kernel and userspace primitives.  
**Status:** implementation added; exact-head CI and repeated QEMU evidence pending.

## Rust host stress

`src/stress.rs` drives 4,096 complete child lifecycles through the real `ProcessTable`. Each cycle:

- Reserves a generation-tagged child, moves it through runnable/running/exited, checks the parent's exit status, reaps it and rejects the stale PID.
- Allocates a managed physical-frame lease, creates a second owner lease, verifies both owners, releases the first lease without freeing the page, then releases the final lease and verifies that all 64 frames return to the free baseline.
- Fills the real fixed-capacity IPC ring to capacity, verifies overflow rejection, drains it in FIFO order and checks that the queue returns empty.
- Creates a channel capability, verifies read authorization, revokes it and confirms that the stale handle no longer authorizes access.

The test is deterministic and allocation-bounded in the kernel primitives under test. It validates state-machine and ownership accounting; it is not a real parallel execution test and does not replace target-side testing.

## Zig service-supervisor stress

`zig/user/stress_tests.zig` repeatedly launches and observes a service through the production `Supervisor` interface using a deterministic fake process backend. It verifies one initial launch plus exactly eight permitted retries, that every completed child identity is cleared, and that the service becomes failed rather than restarting indefinitely after the budget is exhausted.

## CI and QEMU boundary

Host checks and Quality run the Rust library tests and Zig host tests. The QEMU reliability soak now runs those integrated host suites before building both ARM targets, repeating the 15-profile boot matrix and repeating the resident-service QEMU qualification.

A successful host stress test proves the tested state machines behave as expected under the simulated sequence. A successful QEMU soak proves only the documented QEMU virt configurations and workload. Neither proves SMP behavior, physical-device support, power-loss durability or production security.

## Remaining work

- Add address-space create/map/unmap/destroy pressure to target-side QEMU tests with frame and page-table accounting.
- Add guest-visible repeated process spawn/exit, IPC saturation and service crash/restart workload coverage where the existing self-test ABI can exercise the real syscall paths.
- Retain raw logs and exact commit/environment metadata for soak and benchmark runs.
- Keep FAT32 interruption testing, storage transaction design, image rollback and independent security review as separate release gates.
