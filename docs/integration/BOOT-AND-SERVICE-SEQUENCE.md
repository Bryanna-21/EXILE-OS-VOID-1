# K8 — Boot and Resident Service Sequence

## Boot ownership

The Rust kernel remains the authoritative boot and process-control layer. It validates FDT and memory/device handoff, initializes the scheduler and supported VirtIO devices, mounts an existing validated filesystem when present, and loads the embedded Zig init ELF into user mode. The kernel does not delegate MMIO, DMA or framebuffer mappings to userspace.

The designated odd-PID init process is the service supervisor. The even-PID init instance performs its independent bounded boot/file checks and exits; it does not consume input events. This leaves the input broker as the single userspace consumer of keyboard/pointer events.

## Service dependency graph

| Order | Service | Dependency | Delegated authority |
|---:|---|---|---|
| 1 | Runtime registry | None | None |
| 2 | Network | Runtime | Network READ/WRITE |
| 3 | Input broker | Runtime | Input READ |
| 4 | System UI | Runtime and input broker | GPU WRITE |

Before launching any child, the supervisor verifies that transferable network READ/WRITE, input READ and GPU WRITE grants exist. If a kernel-only acceptance profile omits VirtIO devices, the graph is skipped without leaving partial children behind. Otherwise the fixed manifest is topologically ordered. Each child is launched from the validated embedded init ELF, receives a kernel-created parent/child IPC channel, receives only its declared device authority, and completes a readiness handshake before the next dependent service starts.

## Startup and steady state

1. Init runs its existing block, network, DNS, graphics and filesystem checks before transferring device authority.
2. The supervisor registers the four service descriptors and validates their dependencies.
3. Init enumerates its own capabilities, obtains a public device-class value, duplicates a transferable handle and transfers a rights-attenuated copy to the target direct child. The parent's original handle remains available for restart.
4. Runtime validates and registers the built-in application manifests. Network validates the DHCP configuration and probes the gateway. Input broker registers keyboard/pointer devices and begins polling. System UI renders and presents an initial scanout frame.
5. Each service emits readiness and then periodic heartbeats. The supervisor polls IPC and child status without blocking on one worker.
6. The input broker queues a validated key event and sends it to the supervisor. The supervisor forwards the event to system UI, which updates its next GPU frame.

## Failure and shutdown

Abnormal exit and missed-heartbeat deadlines are separate failure modes. The supervisor polls for exit, and it can terminate only a live direct child it owns. It then waits/reaps through the ordinary kernel lifecycle path, applies the bounded restart budget and delegates a fresh duplicate of the required device capability.

Shutdown proceeds in reverse dependency order: system UI, input broker, network, runtime. Each worker acknowledges stop and is waited/reaped. The parent does not report a clean shutdown until every started service has been handled through this path.

## Production and QEMU modes

Production builds keep the service graph resident. The CI image is built with `NEBULA_SERVICE_TEST=1`; the same worker loops run for a bounded interval, exercise abnormal-exit restart and hung-worker watchdog recovery, verify real KEY_A delivery and GPU scanout, then stop and reap every worker so QEMU can exit.

Use:

```bash
NEBULA_SERVICE_TEST=1 ./build.sh all
./run.sh aarch64
./run.sh armv7
```

Omit `NEBULA_SERVICE_TEST` for a production-resident image. The finite QEMU harness is not expected to terminate a production-resident service graph by itself.

## Evidence and limitations

AArch64 and ARMv7-A QEMU runs require service manifest/capability delegation, heartbeat, crash restart, hung-worker watchdog restart, graceful shutdown, input-broker KEY_A and system-UI scanout markers. The broader workflow also checks GPU/network/block/input recovery, filesystem persistence and the 15-configuration acceptance matrix.

The runtime registry does not yet load arbitrary installed executables. The UI is a resident scanout service, not a complete desktop/window manager. The network service does not imply TCP or DHCP renewal. QEMU evidence does not establish physical-board support, SMP or IOMMU isolation.
