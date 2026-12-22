# U2 — Zig init and service-manager core

## Scope of this increment

This increment implements the deterministic service-orchestration core in
zig/user/service_manager.zig. It is fixed-capacity (16 services), so it does
not require a kernel heap or an allocator supplied by a process loader.

It provides:
- service registration with unique names;
- dependency validation and dependency-ordered readiness;
- explicit starting, running, stopping, stopped, restart-pending and failed
  states;
- normal-stop and abnormal-failure handling;
- bounded restart policies (never, on_failure, and always);
- state, name and restart-count queries.

Dependencies must be registered before their dependents. This gives the
registry a topological registration order and prevents cycles without a
runtime graph allocator.

## Deliberate boundary

The manager is an orchestration state machine. It does not create, load,
schedule, signal or wait for processes. The current Rust kernel exposes only
yield, sleep, exit, ticks and bounded UART write to userspace. It does not
provide process creation, ELF loading, wait/status retrieval, IPC, or a
general memory-mapping API.

Consequently, this increment does not claim that an init process can yet
launch independent service processes. The next integration gate requires
those kernel facilities and a versioned ABI extension. Until then, service
transitions are driven by a future process-supervisor adapter and are covered
as host-side state-machine behavior.

## Verification

The Zig userspace workflow runs the service-manager tests together with the
existing ABI/runtime tests and cross-builds the freestanding userspace target
for AArch64 and ARMv7-A. Those checks validate compilation and state-machine
behavior, not execution of the ELF by the kernel.
