# Release Readiness

<badge>NOT RELEASE READY</badge>

The two-week target is a QEMU-qualified release candidate for the documented ARM64/ARMv7-A virtual platform. Physical-device readiness is a separate board-port gate and cannot be inferred from QEMU. A release may be declared ready only when every mandatory end-to-end gate has current-head evidence.

| Gate | Current state | Remaining evidence/work |
|---|---|---|
| Rust authoritative kernel, AArch64 + ARMv7-A | Implemented and QEMU-tested | Physical SoC/board port and qualification |
| Managed memory/address spaces | Implemented with bounded registries | Long-duration pressure, adversarial and lifecycle stress |
| ELF process loading and lifecycle | Implemented in constrained embedded-init model | Generic executable-file loader and broader process/resource lifecycle fuzzing |
| Parent/child IPC and capabilities | Bounded policy, explicit rights attenuation, duplicate/transfer, nonblocking polling and direct-child watchdog termination | Independent security review and broader abuse testing |
| GICv2, timer and scheduler | Operational on QEMU virt | Interrupt/timer stress; SMP remains unsupported |
| VirtIO block and mounted NebulaFS/FAT32 | QEMU-tested; retained-volume reboot and cross-architecture tests | Flush negotiation, crash consistency and physical media testing |
| VirtIO network | DHCP discovery, bounded raw Ethernet/ARP and K8 resident network worker | TCP, DHCP renewal, DNS retry/cache policy and physical NICs |
| UDP/DNS | Bounded UDP endpoint table and one QEMU DNS transaction | General socket syscalls, concurrent delivery and resilient DNS policy |
| VirtIO GPU/compositor | 2D scanout, compositor syscall and K8 resident system-UI worker | Complete window/focus integration, accelerated rendering and physical display |
| VirtIO input | Keyboard/pointer delivery through K8 input broker | Complete gesture/focus policy and physical devices |
| Device recovery | Network/block/GPU/input deterministic QEMU fault injection and recovery | Broader stress/fuzz campaigns and physical-device recovery |
| Service supervision | K8 branch implements four resident workers, manifests, capability delegation, heartbeats, crash restart, hung-worker watchdog and graceful shutdown | Exact current-head CI must pass; then long-duration soak and fault-budget exhaustion tests |
| Application runtime | K8 resident runtime service validates/registers built-in app manifests | Generic app process launch, package install/authenticity, atomic update/rollback and desktop wiring |
| Security | Capability and software DMA policy implemented | IOMMU-backed isolation where available, fuzzing and independent review |
| Performance | Not release-qualified | Reproducible benchmarks and raw logs with thresholds |
| System image/release packaging | NBI/system image foundations exist | Reproducible bundle verification, initramfs behavior, checksums, version metadata and rollback instructions |
| Physical-device/SoC support | Not qualified | Named board, boot firmware, memory map, drivers, power/thermal policy and physical test evidence |

## K8 branch qualification

The active K8 branch replaces the short-lived worker demo with a four-service graph: runtime registry, network, input broker and system UI. Init duplicates and transfers attenuated device capabilities to direct children. The supervisor monitors heartbeats and child exit state, restarts abnormal exits, terminates/reaps hung workers after a deadline and performs reverse-order shutdown.

The QEMU image uses `NEBULA_SERVICE_TEST=1` to exercise the same resident worker implementations for a finite interval. Production builds omit that flag and keep the supervisor resident. The exact branch head is not ready to merge until all required current-head workflows pass on AArch64 and ARMv7-A.

## K9 release gates

K9 is the final integrated QEMU release-candidate milestone. It must attach the application lifecycle manager to executable loading, complete the bounded TCP/DHCP-renewal path, negotiate and exercise VirtIO flush only when advertised, establish an honest filesystem crash-consistency contract, run long-duration service/process/storage/network stress, produce reproducible benchmarks, and verify the system image and release artifacts.

No CRC-only package metadata may be described as authenticated. No unsupported flush may be described as durable. No userspace manifest permission may be described as a kernel-enforced sandbox. No QEMU result may be described as physical-device qualification.

The kernel remains single-core, GICv3 is unsupported, and the software DMA domain is not an IOMMU. A physical release requires separate board-specific evidence.
