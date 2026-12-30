# Real-hardware readiness audit

**Status: QEMU-qualified foundation; not yet qualified for a physical phone or development board.**

This audit separates defects that can be fixed without selecting a board from work that requires a real SoC, bootloader and device tree. A passing `qemu-system-aarch64` or `qemu-system-arm` run is not evidence that a phone's peripherals or firmware handoff are supported.

## Fixed in this change: DMA cache coherency

The kernel enables data caches and maps ordinary RAM as write-back cacheable memory. The VirtIO block, network, GPU and input drivers previously relied on Rust memory fences around DMA queue publication and completion polling. A fence orders CPU memory accesses; it does not clean or invalidate cache lines for a non-coherent DMA master.

The kernel now provides `nebula_core::dma_cache` for both AArch64 and ARMv7-A:

- Reads the data-cache line size from the architecture cache feature register.
- Cleans CPU-produced buffers before device reads.
- Cleans and invalidates device-write buffers before ownership is transferred.
- Invalidates device-write buffers after completion before the CPU consumes them.
- Uses the architecture's cache-maintenance instructions bracketed by `DSB SY` barriers.
- Rounds maintenance to cache-line boundaries and rejects address arithmetic overflow.
- Page-aligns DMA objects that could otherwise share cache lines with unrelated CPU-owned data.
- Applies synchronization to block requests/data/status, network queues and packet buffers, GPU command/control/framebuffer memory, and input event queues.

The software `DmaDomain` remains an authorization/range checker. It is **not** an IOMMU and does not translate bus addresses or stop a misbehaving bus master.

## Hardware blockers still open

| Area | Current repository behaviour | Required before physical-board qualification |
|---|---|---|
| RAM and image placement | Kernel entry validation and linker scripts use the QEMU `virt` memory layout, including the 0x40000000 RAM base. | Add a board boot profile or a relocatable image/early memory handoff. Validate the DTB and image against the board's actual RAM banks. |
| Device Tree buses | The FDT parser now follows bounded `ranges` mappings from a device's immediate parent bus through each ancestor bus to the root, including empty identity mappings. Missing mappings, partial coverage, malformed tuples, and arithmetic overflow are rejected. Synthetic multi-level translation tests cover parent-order composition. | Add full DTB fixtures from representative physical boards and validate PCI/bridge-specific address spaces and interrupt routing. |
| MMIO mapping | DTB MMIO regions are checked for overflow, overlap with RAM/reserved memory, and overlap with one another. The existing low Device aperture remains identity-mapped; validated high windows are installed as page-granular Device mappings before drivers initialize. | Extend the bounded high-MMIO apertures and table capacities for a selected board, and qualify the exact board DTB and peripheral windows. |
| Interrupt controller | Kernel boot accepts GICv2; GICv3 is explicitly reported unsupported and rejected. | Implement GICv3 distributor/redistributor discovery and system-register CPU interface, then test both supported GIC generations. |
| DMA addressability | Current VirtIO devices receive identity-mapped kernel addresses. Software mappings do not provide SMMU/IOMMU isolation. | Add a platform DMA mapping interface and either a verified identity-DMA contract or SMMU/IOMMU integration. Validate address width and cache coherency for each device. |
| Device drivers | Current hardware drivers are QEMU VirtIO-MMIO v1 block/network/GPU/input plus PL011 UART. | Add native drivers for the chosen board's boot storage, display, touch, connectivity, sensors and power/clock/reset/pinctrl controllers. |
| Device interrupts | Current VirtIO queues are polled. | Add and qualify interrupt-driven completion/notification paths where the board and driver support them. |
| CPU topology | Secondary CPUs are discovered and parked; SMP is intentionally disabled. | Keep single-core until per-core startup, GIC routing, scheduler synchronization, TLB shootdown and DMA ownership are qualified. |
| Power and thermal | No board-specific regulator, clock, reset, pinctrl, thermal or battery-management stack is present. | Implement and validate the board's power sequencing and thermal safety interfaces. |
| Physical qualification | CI boots QEMU `virt`; no physical board is part of the current acceptance matrix. | Test on a named board with its exact bootloader, firmware, DTB and storage. Record serial logs and peripheral results. |

## Additional hardening in this change

The FDT parser translates direct SoC child resources through the SoC node's `ranges` entries and rejects unmapped or partially covered resources. MMIO resource validation rejects arithmetic overflow, duplicate/overlapping windows, and conflicts with RAM or reserved-memory ranges. Architecture MMU setup then installs page-aligned Device mappings for supported high windows before driver initialization; unsupported address ranges, page-table conflicts, and capacity exhaustion stop boot rather than allowing a later driver access to fault.

Nested translation is bounded by the parser's fixed depth and per-bus range limits; it is generic for standard address-cell `ranges` tuples but does not yet implement PCI-specific address-space flags or interrupt-map routing. The kernel now builds a bounded DTB-derived high-MMIO allow-list before enabling device drivers. AArch64 uses shared L2/L3 tables for identity-mapped Device pages in its 39-bit translation range; ARMv7-A uses shared coarse tables and 4-KiB small pages in the 3–4 GiB window. Both paths round resources to page boundaries, reject address-width overflow, reject windows that enter the current RAM aperture, reject page-rounded RAM/reserved overlaps and duplicate pages, and fail closed when their static table/page capacities are exceeded. Each architecture also runs a boot-time synthetic mapper self-test that walks the generated Device descriptors and verifies rejection of unsupported and duplicate mappings before installing the DTB allow-list. The current limits are 2,048 AArch64 mapped pages across 2 L2 roots and 4 L3 tables, and 4,096 ARMv7-A mapped pages across 16 coarse tables. Low MMIO below `0x40000000` continues to use the existing early Device mapping. These bounded apertures are not a substitute for a board-specific address-space policy or physical-board qualification.

## Historical CI failures reviewed

The Actions history contains repeated failures during the recent integrated-system work. The most hardware-relevant examples were QEMU boot/qualification failures rather than formatting failures:

- A 2026-12-28 AArch64 run rejected embedded service child entry points, reported `NEBULA-INIT: supervised services FAIL`, and failed the simultaneous managed-ELF address-space frame-reclamation self-test (48 passed, 1 failed). This was a real memory/process-lifecycle regression, not a formatter issue. [Run 52385472217](https://github.com/Bryanna-21/EXILE-OS-VOID-1/actions/runs/52385472217).
- A 2026-12-25 QEMU run passed all 48 kernel self-tests but failed the userspace file-syscall acceptance test at `open-create`. The current workflow now explicitly runs NebulaFS and FAT32 create/read/write/persistence checks across reboots and an AArch64-to-ARMv7-A handoff. [Run 51744780106](https://github.com/Bryanna-21/EXILE-OS-VOID-1/actions/runs/51744780106).
- A 2026-12-24 ARMv7-A build exceeded an earlier 1 MiB linker limit. The current ARMv7-A linker assertion has been raised to the first 2 MiB of RAM, but both linker scripts still use fixed QEMU load addresses and are not board-generic. [Run 51544451228](https://github.com/Bryanna-21/EXILE-OS-VOID-1/actions/runs/51544451228).
- A 2026-12-29 AArch64 run built successfully and passed most kernel self-tests, but service-worker processes faulted during supervised-service startup. The log ended with `NEBULA-INIT: supervised services FAIL`; the generic kernel self-test PASS line did not mean the complete system acceptance test had passed. [Run 52613932125](https://github.com/Bryanna-21/EXILE-OS-VOID-1/actions/runs/52613932125).
- A 2026-12-30 ARMv7-A run reached the same broad stage but reported `NEBULA-SERVICE: worker readiness failed` and `NEBULA-INIT: supervised services FAIL`. [Run 52718239262](https://github.com/Bryanna-21/EXILE-OS-VOID-1/actions/runs/52718239262).
- The later mainline QEMU qualification run completed successfully on both AArch64 and ARMv7-A. The boot harness checks the supervised-service success markers, so these older regressions are not silently accepted as a complete boot. [Run 52731328330](https://github.com/Bryanna-21/EXILE-OS-VOID-1/actions/runs/52731328330).

The service/ELF failures are historical regressions that current QEMU qualification now catches. They should remain in the regression suite.

## Qualification rule

Do not mark EXILE-OS as real-hardware-ready until a specific board has a reviewed boot handoff, translated DTB resources, supported interrupt controller, safe DMA mapping/coherency, native drivers, and repeatable cold-boot/reboot/storage/network/input/display tests. Until then, describe the project as QEMU-qualified only.
