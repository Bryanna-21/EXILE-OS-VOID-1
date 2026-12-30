# K8 — Complete System Integration and Qualification

**Scope:** process-isolated, resident system services on the supported AArch64 and ARMv7-A QEMU virt platforms.  
**Implementation branch:** `kernel/k8-complete-system-integration-2026-12-29`

K8 replaces the earlier short-lived boot-worker demonstration with a persistent service graph. The Rust `no_std` kernel remains authoritative. Zig implements the service supervisor and service processes. The existing syscall ABI remains version 1; the new service-control operations are additive.

## Integrated boot baseline

The supported boot contract remains:

- AArch64 is the primary qualification architecture; ARMv7-A is compatibility-tested.
- QEMU `virt`, GICv2, PL011 and FDT-discovered VirtIO-MMIO are the qualification platform.
- The kernel validates and loads the embedded Zig init ELF into user mode.
- The kernel remains single-core. SMP and GICv3 are not enabled or claimed.
- Existing NebulaFS v1 and FAT32 volumes are mounted without formatting or rewriting unknown media.
- Existing block, network, input and GPU recovery code remains kernel-owned and bounded.

## Resident service graph

The designated odd-PID init process first preflights transferable network READ/WRITE, input READ and GPU WRITE grants. It starts no workers unless all three device classes are available; kernel-only acceptance profiles without VirtIO devices skip the graph cleanly rather than partially launching children. When the grants are present, init registers and starts four direct-child services from the validated init ELF. The graph is fixed-capacity and topologically ordered.

| Service | Dependency | Device authority | Work performed |
|---|---|---|---|
| Runtime | None | None | Validates and registers built-in application manifests; owns the runtime metadata registry |
| Network | Runtime | Network READ/WRITE | Validates the DHCP configuration and performs an ARP gateway health probe |
| Input broker | Runtime | Input READ | Polls VirtIO input, validates device IDs, queues typed events and reports KEY_A delivery |
| System UI | Runtime, input broker | GPU WRITE | Owns the compositor scanout buffer and continually submits bounded status frames |

Workers are long-lived in production builds. Each worker receives a start command, completes its own readiness work, emits a readiness event and then enters a resident loop. Heartbeats are sent through kernel-created parent/child IPC channels. The supervisor drains IPC nonblockingly and polls child exit state without blocking on any one service.

The system UI receives input-broker events through the supervisor and updates its rendered state. Device operations are performed by the process that owns the corresponding capability; the parent does not expose MMIO, DMA addresses, queue descriptors or framebuffer mappings to userspace.

## Capability delegation and ABI

Device authority is never inherited implicitly. The kernel grants initial capabilities to init. The supervisor retains each original grant and delegates a separately duplicated, rights-attenuated handle to the intended direct child.

| Syscall | Number | K8 use |
|---|---:|---|
| `SYS_CAP_TRANSFER` | 25 | Move a duplicate to a live direct parent/child with a subset of its rights |
| `SYS_RECV` | 9 | Existing blocking receive, unchanged |
| `SYS_WAIT_NONBLOCK` | 35 | Poll child status without blocking |
| `SYS_RECV_NONBLOCK` | 36 | Poll the caller's IPC queue without blocking |
| `SYS_WAIT` | 7 | Existing blocking wait/reap, unchanged |
| `SYS_CAP_DEVICE_CLASS` | 32 | Return a public device class for a caller-owned device capability without exposing its kernel object ID |
| `SYS_CAP_DUPLICATE` | 33 | Duplicate a transferable handle while retaining the parent's original authority |
| `SYS_TERMINATE_CHILD` | 34 | Let a parent terminate only its own live direct child after a watchdog deadline |

The device-class values are stable public categories (block, network, input and GPU), not kernel object identifiers. Duplication requires the source grant's TRANSFER right and a requested rights mask that is a subset of the source rights. The subsequent transfer moves only the duplicate. The parent retains its original capability so a failed worker can be restarted and granted a fresh duplicate. Children receive only the READ/WRITE rights declared in their service descriptor; TRANSFER is not passed down.

The terminate operation accepts only a live direct child of the caller. The kernel marks that process exited, closes its VFS ownership, and leaves final image/handle/IPC reclamation to the normal wait/reap path. It is not a general process-kill interface and cannot target unrelated processes or a parent.

## Restart, watchdog and shutdown policy

Each service descriptor declares dependencies, a bounded `on_failure` retry budget and its required device class/rights. Startup failures and abnormal exits move a service through `restart_pending`; retries stop at the declared limit. A normal stop is not treated as a failure.

Workers send periodic heartbeats. The supervisor:

1. drains available IPC events without blocking;
2. polls child status for exit/fault completion;
3. detects missed heartbeat deadlines;
4. terminates an unresponsive direct child through the parent-only kernel operation;
5. reaps the child, applies the retry budget and starts a fresh process with a new attenuated device grant.

The QEMU service test deliberately exercises both an abnormal worker exit and a worker that stops heartbeating. It verifies restart and then sends stop commands in reverse dependency order. Each worker acknowledges stop and is waited/reaped before the service test exits.

## Runtime manifest boundary

The resident runtime service parses and registers the built-in launcher, settings and terminal manifests in its owned registry. This verifies service ownership and metadata lifetime. It does **not** claim that arbitrary package files can be installed or launched. The generic application lifecycle backend, package extraction/authenticity, executable-file loading and a complete graphical application shell remain K9 work.

## QEMU qualification mode

Production builds keep the service supervisor and workers resident. CI needs a finite boot so QEMU can return to the workflow; the Zig build therefore has a dedicated service-test option:

```bash
NEBULA_SERVICE_TEST=1 ./build.sh all
./run.sh aarch64
./run.sh armv7
```

The ARM/QEMU workflow sets `NEBULA_SERVICE_TEST=1` for its qualification image. A normal release build omits the variable and builds resident services. Do not use a production-resident image with the finite `run.sh` harness unless a separate shutdown mechanism is supplied.

Both architectures must emit the service manifest/capability delegation, heartbeat, crash restart, hung-worker watchdog restart, graceful shutdown, input-broker KEY_A and system-UI scanout PASS markers. The workflow also retains the existing host, quality, Zig, ARM build, GPU/network/block/input timeout-recovery, NebulaFS/FAT32 persistence and 15-configuration QEMU acceptance checks.

## Evidence boundaries and remaining work

K8 establishes a resident, process-isolated service graph on QEMU. It does not establish:

- physical SoC/board support, Wi-Fi, power management, thermal behavior or real touchscreen/display support;
- SMP, GICv3 or IOMMU-backed DMA isolation;
- TCP, DHCP lease renewal, concurrent general-purpose socket syscalls or a complete network stack;
- a generic application `exec` loader, package installer, publisher authentication or a complete desktop;
- crash-atomic filesystem transactions or a durability guarantee where the device does not advertise flush support;
- independent security review, fuzzing or long-duration physical-hardware stress.

These are tracked in K9 and the release-readiness matrix. QEMU PASS markers must not be presented as physical-device qualification.

## Implementation files

- `zig/user/service_manifest.zig`: declarative service graph and least-privilege device policy.
- `zig/user/service_manager.zig`: dependency, state and bounded retry policy.
- `zig/user/supervisor.zig`: process launch, nonblocking polling, termination, wait/reap and restart state.
- `zig/user/kernel_backend.zig`: adapter to the Rust kernel's process and IPC syscalls.
- `zig/user/boot_services.zig`: persistent runtime, network, input-broker and system-UI workers plus bounded QEMU exercise.
- `src/handles.rs` and `src/kernel.rs`: duplicate/transfer authority, typed device-class query and direct-child termination.
- `zig/user/abi.zig` and `zig/user/syscall.zig`: stable userspace declarations and wrappers.
- `build.zig`, `build.sh`, `run.sh`, `.github/workflows/arm-qemu.yml`: production/test build selection and mandatory QEMU markers.
