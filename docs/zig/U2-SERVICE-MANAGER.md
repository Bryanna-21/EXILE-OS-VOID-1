# U2 — Zig init and service-manager core

## Implemented foundation

zig/user/service_manager.zig provides a deterministic fixed-capacity orchestration state machine (16 services). It supports unique service registration, dependency validation and ordering, starting/running/stopping/stopped/restart-pending/failed states, normal-stop and abnormal-failure handling, bounded restart policies, and state/name/restart-count queries.

Dependencies must be registered before dependents. This gives the registry a topological registration order and prevents cycles without a runtime graph allocator.

## Current kernel integration

The later supervisor adapter in zig/user/supervisor.zig connects service lifecycle orchestration to ABI v1 child spawn, IPC and wait/reap. The embedded init uses this path during AArch64 and ARMv7-A QEMU qualification, launching three lifecycle workers sequentially and checking start/readiness/stop handshakes. The QEMU workflow requires the supervised-services PASS marker.

## Deliberate boundary

The current boot workers are short-lived qualification processes, not persistent production daemons. There is no production service manifest, durable service registry, general process signal API, crash-loop policy under sustained faults or fully integrated device-service ownership. Host tests validate the service state machine; QEMU validates the bounded spawn/IPC/wait lifecycle.
