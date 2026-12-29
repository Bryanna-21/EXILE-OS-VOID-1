# U2 — Zig Init, Service Manifest and Resident Supervisor

## Service manager

`zig/user/service_manager.zig` is a fixed-capacity orchestration state machine. It supports unique service registration, dependency validation and topological startup, starting/running/stopping/stopped/restart-pending/failed states, normal-stop and abnormal-failure handling, bounded restart policies, and state/name/restart-count queries.

The production graph is declared in `zig/user/service_manifest.zig`. It contains four services: runtime registry, network, input broker and system UI. Every descriptor defines its dependencies, restart budget and optional device class/rights. A manifest test verifies ordering and that children never receive TRANSFER rights.

## Kernel supervisor adapter

`zig/user/supervisor.zig` connects service state to the Rust kernel through `zig/user/kernel_backend.zig`. The adapter supports:

- launch of a validated embedded-ELF entry as a direct child;
- bounded start/readiness/stop IPC;
- blocking wait/reap and nonblocking child-status polling;
- direct-child termination for a worker that misses its heartbeat deadline;
- failure accounting and bounded restart;
- fresh device-capability delegation after restart.

A supervisor backend must provide launch and wait operations. Production backends also provide nonblocking poll and direct-child terminate callbacks. Host tests use deterministic fake backends to validate restart and watchdog transitions.

## Capability ownership

Init retains its original kernel-granted device handles. For each service launch it identifies the public device class, duplicates the source handle while retaining the parent's copy, and transfers the duplicate with only the service's required rights. The network worker receives READ/WRITE, input broker receives READ, and system UI receives WRITE. No child receives TRANSFER, and no child inherits another service's device grants.

The runtime registry receives no device capability. The block-device grant remains with init and kernel storage paths; it is not delegated to a generic service.

## Resident service behavior

- Runtime registry validates launcher, settings and terminal manifests and stores them in a fixed-capacity registry.
- Network validates the current DHCP lease/configuration and probes the configured gateway using ARP.
- Input broker polls validated VirtIO input events, queues typed events and reports KEY_A delivery.
- System UI owns its GPU write capability, renders status frames and updates its display state when the broker routes a key event.

Workers send periodic heartbeats over their kernel-created IPC channels. The supervisor uses nonblocking receive and wait to monitor all children. If a worker exits abnormally, it is reaped and restarted within policy. If a worker remains alive but stops heartbeating, the parent terminates only that direct child, reaps it and restarts it within the same policy.

## QEMU service qualification

The normal production build keeps the supervisor and workers resident. CI builds a finite test image with `NEBULA_SERVICE_TEST=1`. The same service implementations run in this image, but the supervisor deliberately causes an abnormal runtime exit, recovers a hung network worker through its watchdog, verifies persistent heartbeats and real input/UI activity, then stops workers in reverse dependency order and reaps them.

The workflow requires explicit PASS markers on both AArch64 and ARMv7-A. A service test is not accepted from compilation alone; the runtime markers, host state-machine tests and full QEMU matrix must pass.

## Boundaries

The runtime worker owns app metadata, not a general executable loader. Package installation, app-to-process launch, full window focus/compositor/input integration, TCP, DHCP renewal, flush-backed storage durability, long-duration soak tests and physical hardware qualification are K9/release gates. The kernel remains single-core; this service policy is not SMP-safe by itself.
