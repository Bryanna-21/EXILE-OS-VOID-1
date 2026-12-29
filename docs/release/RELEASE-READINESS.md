# Release Readiness

<badge>NOT RELEASE READY</badge>

A release may be declared ready only when every mandatory end-to-end gate has current-head evidence. Compilation, host tests and QEMU alone do not establish physical-device readiness.

| Gate | Current state | Remaining evidence/work |
|---|---|---|
| Rust authoritative kernel, AArch64 + ARMv7-A | Implemented and QEMU-tested | Physical SoC/board port and qualification |
| Managed memory/address spaces | Implemented with bounded registries | Long-duration pressure, adversarial and lifecycle stress |
| ELF process loading and lifecycle | Implemented in constrained model | Broader process/resource lifecycle and fuzzing |
| Parent/child IPC and capabilities | Implemented with bounded kernel policy | Independent security review and broader abuse testing |
| GICv2, timer and scheduler | Operational on QEMU virt | Interrupt/timer stress; SMP remains unsupported |
| VirtIO block and mounted NebulaFS/FAT32 | QEMU-tested | Flush barriers, crash consistency and physical media testing |
| VirtIO network | DHCP and bounded raw Ethernet/ARP QEMU-tested | Deterministic timeout injection, DHCP renewal, TCP and physical NICs |
| UDP/DNS | Bounded UDP endpoint table and one QEMU DNS transaction | General socket syscalls, concurrent delivery, DNS cache/retries |
| VirtIO GPU/compositor | 2D scanout and compositor syscall QEMU-tested | Broader window-server integration, accelerated rendering and physical display |
| VirtIO input | Keyboard event delivery QEMU-tested | Deterministic input recovery injection, complete input stack and physical devices |
| Device recovery | Network/block/GPU paths wired; GPU fault injection qualified; input per-device recovery on PR #90 branch | Deterministic network/block/input fault injection and physical-device recovery |
| Service supervision | Short-lived worker lifecycle qualified at boot | Persistent daemons, restart policy under sustained faults and production manifests |
| Security | Capability and software DMA policy implemented | IOMMU-backed isolation where available, fuzzing and independent review |
| Performance | Not release-qualified | Reproducible benchmarks and raw logs |
| Physical-device/SoC support | Not qualified | Board-specific boot, drivers, power, thermal and reliability evidence |

## Current K8 branch notes

PR #90 adds independent bounded VirtIO input-device recovery. A queue fault is recorded per device; the affected transport is reset and its DMA mappings are revoked only after reset acknowledgement; that device's queue is rebuilt with a bounded retry budget. A failed device is quarantined without disabling the other input device. This branch does not yet include deterministic input transport fault injection, so runtime recovery remains less strongly qualified than the GPU path.

The kernel remains single-core, GICv3 is unsupported, and the software DMA domain is not an IOMMU. QEMU evidence must not be presented as physical-device validation.
