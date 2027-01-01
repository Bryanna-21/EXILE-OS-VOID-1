# Nebula Mobile Rust Kernel — Implementation Roadmap

**Roadmap revision:** 2026-12-30  
**Active milestone:** K12 filesystem reliability and release qualification. K11 is present on main; no numbered sub-milestones are used.

Rust remains the authoritative `no_std` kernel. Assembly is limited to CPU entry, exception vectors, context switching and privilege transitions. Zig remains userspace and system-services code. SMP stays disabled.

## K1 — Boot and architecture foundations

K1 and its FDT/boot-contract hardening are present in main. AArch64 and ARMv7-A QEMU virt boot paths remain the supported integration baseline. Secondary CPU execution remains disabled.

## K2 — Dynamic memory management

**Complete.** PR #24 is merged into main.

- Managed frame-pool reservations, usable-page membership, generational owner-bound leases and shared lease lifetime.
- Multi-bank/reserved-overlay RAM identity mapping at 4-KiB granularity on AArch64 and ARMv7-A.
- Dynamically owned page-table frames, address-space creation/destruction, arbitrary validated map/unmap/protect ranges, shared mappings, and intermediate-table reclamation.
- Process ELF image and private stack ownership through managed address spaces, including guard-page isolation.
- Transactional rollback and bounded registry exhaustion/recovery, plus allocation-pressure, process-lifecycle and QEMU memory-map qualification.

See K2-MEMORY-MANAGEMENT.md for the exact bounded limits and validation record.

## K3 — Interrupts and timers

**Complete for the supported GICv2 QEMU virt platform.**

- Checked GICv2 SPI enable/disable and a bounded IRQ registry with registration, dispatch and unregister.
- Frequency-aware monotonic nanosecond timekeeping.
- Generation-tagged pollable and callback deadlines, hardware timer reprogramming to the next deadline/tick, and scheduler tick catch-up.
- Generation-safe timed thread wakeups and a dedicated deferred-work kernel worker that executes callbacks outside interrupt context.
- Host tests, live-kernel regressions and the full 15-configuration QEMU matrix pass on implementation commit `7b9fd6145f3fb4d739ae49359919ddaee804ee15`.

GICv3, FIQ policy, interrupt affinity, nested interrupt policy and SMP-safe controller locking remain unsupported. The scheduler retains 100-Hz tick preemption; deadline timers add higher-resolution wakeups, not a replacement preemption model. Device-specific handlers are integrated with the operational drivers under K6.

See K3-INTERRUPT-TIMER-SUBSYSTEM.md.

## K4 — Multitasking and synchronization (partially implemented)

AArch64 and ARMv7-A context switching and fixed-slot preemption are integrated with process IDs, ELF lifecycle and cleanup. Bounded generation-tagged FIFO wait queues, kernel mutex state, lock-order diagnostics, blocking SYS_RECV and blocking parent/child SYS_WAIT are implemented with trap-frame retry on both architectures. These mechanisms are serialized by the IRQ-masked single-core critical section; they are not SMP-safe. Contention, cancellation, child-fault wakeup and unified thread/resource lifecycle ownership remain incomplete. K8 adds 16 repeated parent/child IPC process lifecycles with frame-count restoration as a bounded regression.

See K4-MULTITASKING.md.

## K5 — Syscall ABI and kernel services (partially implemented)

ABI v1 exposes process spawn/wait, bounded blocking parent/child IPC, PID, one-page data mapping, block sector read/write and file open/read/write/seek/close/directory-read operations. User buffers receive page-by-page permission checks and bounded kernel-buffer copy-in/copy-out; K7 adds narrow architecture-specific user-copy fault recovery and process-owned block/file/IPC rights enforcement. K7 adds capability enumeration, inspection, close and restricted transfer syscalls to ABI v1; arbitrary userspace object creation/grant, arbitrary service channels and a complete Zig ABI contract remain outstanding.

See K5-SYSCALL-AND-KERNEL-ABI.md.

## K6 — Driver framework and devices (partially implemented)

PL011, GICv2, architectural timer and VirtIO block sector reads/writes are used on QEMU virt. The bounded driver registry provides vendor/device matching, generation-tagged device handles, MMIO/IRQ resource claims and lifecycle transitions; the live VirtIO block device is bound and activated through it. The kernel mounts validated NebulaFS v1 or FAT32 media through `NebulaVfs` and exposes file open/read/write/seek/close/directory syscalls to Zig userspace. K8 qualifies reboot and cross-architecture persistence for both filesystems. VirtIO block I/O remains a serialized polling single-request queue without a negotiated flush barrier. K8 also binds a polling VirtIO-MMIO v1 network transport with bounded RX/TX queues and a DHCP request/offer smoke test on QEMU. VirtIO GPU now has a bounded polling 2D scanout path with a kernel-owned DMA-authorized framebuffer and QEMU presentation marker. VirtIO keyboard/pointer input has bounded polling event queues and a capability-checked ABI v1 read path. The Zig software compositor is connected to VirtIO-GPU scanout through ABI v1 syscall 31. Interrupt-driven queues, persistent window/input services and physical-device drivers remain outstanding.

See K6-DRIVER-FRAMEWORK.md.

## K7 — Security and isolation (partially implemented)

ELF W^X checks, page-kind permissions, private address spaces and stack guards, owner-bound frame leases, generational handles, and architecture-specific recoverable user-copy fixups are present. The K7 hardening branch adds process-owned file and parent/child IPC channel capabilities, capability enumeration/inspection/close/restricted-transfer syscalls, MMIO/IRQ resource authorization, a process-bound software driver sandbox policy, and direction-checked DMA descriptor mappings. These software controls are host-tested, but they do not replace a hardware IOMMU. The current QEMU virt platform has no configured IOMMU path, and the sandbox policy is not yet a complete isolated user-mode driver runtime. Comprehensive fuzzing, fault-injection campaigns and independent security review remain outstanding; K7 is not considered fully qualified.

See K7-SECURITY-AND-ISOLATION.md.

## K8 — Complete system integration and resident service supervision

**Implementation scope:** one integrated branch. K8 is considered implemented for the supported QEMU virt system profile when the complete service graph and its recovery/shutdown behavior pass on both architectures.

- Four resident, process-isolated workers are described by a fixed-capacity service manifest: runtime metadata registry, network service, input broker and system UI. Dependency order, required device class, rights attenuation and bounded restart budgets are declared once.
- The designated init process starts services from the embedded ELF and retains original device grants. It duplicates transferable handles, classifies device grants through public device-class values and transfers only the required READ/WRITE rights to direct children. Device authority is not implicitly inherited.
- Additive ABI v1 operations provide typed device-capability inspection, parent-owned capability duplication, separate nonblocking IPC receive and child-wait syscalls, plus direct-child termination. Existing blocking behavior remains unchanged when the optional flag is zero.
- The network worker validates the DHCP configuration and performs a gateway ARP health probe. The input broker consumes real VirtIO keyboard/pointer events and routes the KEY_A event to the system UI. The system UI owns a kernel-authorized GPU capability and maintains scanout frames. The runtime worker owns the application-manifest registry.
- Services send heartbeats. The supervisor polls child exit state, terminates a hung direct child after its heartbeat deadline, reaps resources, applies bounded restart policy and re-delegates a fresh attenuated device grant. Normal shutdown stops workers in reverse dependency order and reaps each child.
- Production builds keep the service graph resident. The QEMU-only `NEBULA_SERVICE_TEST=1` build exercises service readiness, persistent heartbeats, abnormal-exit restart, hung-worker watchdog restart, real input delivery, GPU scanout and graceful shutdown, then exits so CI can complete.
- Existing QEMU acceptance remains mandatory: host tests/Clippy, Zig userspace, AArch64 and ARMv7-A build/boot, GPU/network/block/input recovery injection, NebulaFS and FAT32 reboot/cross-architecture persistence, and the 15-configuration matrix.

K8 does not claim a general application executable loader, complete desktop, TCP stack, DHCP renewal, flush-backed crash durability, SMP, IOMMU or physical-board qualification. The resident runtime validates and registers built-in app metadata; application launch/install is K9 work.

See K8-INTEGRATION-AND-QUALIFICATION.md for the service graph, ABI semantics, production/test build behavior and evidence boundaries.

## K9 — Application runtime, networking and release hardening

**Merged:** PRs #93, #94 and #95. The merged work adds file-backed static-ELF execution, runtime process lifecycle support, Ed25519 package v2 validation and installer contract, negotiated VirtIO block flush, TCP state logic, the Ethernet/IPv4/TCP codec and a bounded active-open TCP session engine.

K9 implementation is merged, with its initial package backend and trust policy intentionally left for K11. K10 has since connected TCP control-packet handling to the resident network service. K11 now adds persistent package storage, publisher trust provisioning APIs and DHCP renewal/rebinding/expiry handling; production root-key configuration, DHCP rediscovery after expiry and crash-consistency/release evidence remain open.

**Current integrated K9 branch work:** adds syscall 37 for capability-checked VFS static-ELF execution, a Zig application lifecycle backend with full-width process handles, a filesystem-seeded AArch64/ARMv7-A executable launch test, Ed25519-signed package v2 validation and a rollback-capable installer interface with an explicit atomic-commit backend contract, a bounded TCP connection/stream state machine, and negotiated VirtIO block flush with QEMU completion evidence. These changes are one integrated K9 branch; they are not split into K9.x milestones.

### Application execution and desktop integration

- Implemented in the integrated branch: the runtime lifecycle manager attaches to a kernel process backend; manifest executable paths launch validated static ELF files through the VFS, with stop/poll and direct-child reaping. The filesystem QEMU profile seeds and launches a tiny executable on both supported architectures. Remaining: dynamic linking, complete application ABI and desktop launch integration.
- Implemented in the integrated branch: package v2 validates bounded metadata and ELF payloads, verifies Ed25519 signatures against a caller-supplied trusted public key, and stages payload writes through a transactional backend with rollback and an atomic-activation contract. Remaining: persistent VFS backend, trust-key provisioning/rotation, registry recovery and install/upgrade/uninstall UI. CRC alone is not authenticity.
- Wire launcher, settings, file manager, terminal, system monitor and network manager to kernel file/process/service APIs. Keep application permissions separate from kernel-enforced capabilities; never describe userspace manifest flags as a sandbox.
- Route input-broker events through window focus and the compositor, present a persistent shell/launcher and exercise app launch/close/crash recovery from the UI.

### Networking

- Complete the bounded IPv4/UDP transport and socket syscalls needed by the runtime, with concurrent endpoint ownership and backpressure tests.
- Implemented in the integrated branch: bounded TCP active-open, sequence/acknowledgement checks, receive buffering, FIN/TIME_WAIT and finite retransmission tests. Remaining: Ethernet/IP packet-path integration, socket syscalls, retransmission timer integration and end-to-end QEMU host-network tests.
- K11 implements DHCP T1 renewal, T2 rebinding, ACK/NAK validation and expiry pause through capability-checked ABI 38. Remaining: full DHCP rediscovery after expiry, DNS retry/cache policy and network-service recovery tests. Do not claim Wi-Fi support without a real radio driver and hardware qualification.

### Storage and reliability

- Implemented in the integrated branch: negotiate VIRTIO_BLK_F_FLUSH only when advertised, submit a real flush request and propagate unsupported/error results; QEMU requires the completed flush marker. Never report durability for an unsupported operation.
- Remaining: define and strengthen the crash-consistency contract for NebulaFS and FAT32; add deterministic interruption/reboot tests around metadata and data writes. Do not claim journaled or power-loss-atomic behavior unless the implementation proves it.
- Add storage pressure, process churn, service restart, queue saturation and long-duration QEMU soak tests with retained raw logs.

### Release engineering and qualification

- Make NBI/system-image construction reproducible and verify every bundle, kernel/init payload and filesystem seed. Mount or explicitly reject unsupported initramfs content; do not imply a seed is active if it is not.
- Add reproducible performance benchmarks for boot, memory pressure, IPC, storage, network and graphics. Store measurements and define pass thresholds rather than using qualitative claims.
- Add parser/protocol/property fuzz targets and adversarial process/capability lifecycle tests. Record remaining software-DMA limitations and independent-review requirements.
- Produce a versioned QEMU release candidate with checksums, build metadata, architecture matrix, known limitations and rollback/recovery instructions.

### Release boundary

The two-week completion target is a QEMU-qualified release candidate for the stated ARM64/ARMv7-A virtual platform. Physical SoC support is a separate board-port and validation program requiring a named target board, boot firmware, memory map, device inventory, power/thermal policy and physical test evidence. A QEMU-green K9 branch must not be represented as physical-device-ready.

## K10 — Live TCP network-service integration

**Current integrated branch:** connect the K9 TCP session manager to the resident Zig network worker and qualify the live packet path on both supported QEMU architectures.

- Preserve the DHCP-derived local address and gateway MAC learned through the validated ARP exchange.
- Drive the session manager from the resident network service's capability-checked Ethernet receive loop and monotonic timer.
- Validate Ethernet-II/IPv4 before handing TCP frames to the TCP session manager; emit ACK and bounded retransmission frames through the existing kernel packet-send syscall.
- Retire sessions on peer RST, timeout or close, increment the generation on slot reuse and reject stale handles.
- Require a QEMU active-open SYN to a deliberately unused gateway port and a returned RST to pass through RX validation and session cleanup on AArch64 and ARMv7-A.
- Keep lifecycle IPC, heartbeats, watchdog recovery and graceful service shutdown operational while the network worker polls packets.

**K10 boundary:** this proves live TCP control-packet transport and RST cleanup, not established external TCP streams or general internet connectivity. Active-open only remains; application stream-write, listen/accept, congestion control, a general socket ABI and TCP application traffic remain future work. DHCP renewal/rebinding/expiry is K11 work; full rediscovery after expiry remains open.

See K10-LIVE-TCP-NETWORK-SERVICE.md.

## K11 — Persistent application package store and DHCP lease resilience

**Implemented on main.**

- Persist complete NBLPKG2 signed envelopes through the existing capability-checked VFS file syscalls. The package manager verifies Ed25519 signatures before installation and revalidates the stored envelope and manifest metadata before returning a package for launch.
- Add a bounded six-application catalog, dual payload slots and per-app activation indexes, plus alternating catalog records. Recovery checks package length and CRC and falls back to the previous valid generation after an interrupted stage or torn record.
- Add root-signed publisher-key bundle provisioning with two alternating trust slots. Publisher/root private keys are never embedded; the release owner supplies the immutable root public key. The software volume has no hardware anti-rollback counter.
- Keep the six-package cap aligned with NebulaFS v1's 32 file slots. NebulaFS individual files are limited to 2 KiB; larger package envelopes require FAT32. Uninstall, garbage collection, user-facing package-store UI and multi-user ownership remain open.
- Retain DHCP lease seconds and server identity in the kernel network configuration. The resident Zig worker performs T1 unicast renewal, T2 broadcast rebinding, bounded retries, DHCPACK/NAK validation and expiry pause. ABI 38 updates the kernel configuration only for a process with network WRITE authority and the existing NIC identity.
- Host tests cover package-catalog multi-app recovery/upgrades, interrupted staging, root-signed publisher bundles, DHCP packet validation and T1/T2/expiry transitions. QEMU NebulaFS/FAT32 persistence profiles require package recovery markers across reboot and architecture handoff; QEMU boot on both architectures requires the lease-manager readiness marker.
- Remaining: configure the production root public key, app launcher integration, anti-rollback hardware, larger packages on NebulaFS, long-duration soak and independent security review. Full DHCP rediscovery after expiry is implemented in the pending K13 network-recovery branch, subject to exact-head CI.

## K12 — Filesystem reliability and release qualification

One integrated branch should define the supported crash-consistency contract for NebulaFS and FAT32, add deterministic interruption/reboot tests around metadata and data writes, add long-duration process/memory/IPC/service/storage/network stress, capture reproducible performance baselines with thresholds, verify release-image contents and checksums, and produce a versioned QEMU release candidate with build metadata and rollback instructions. The active qualification work is tracked in docs/release/K12-RELIABILITY-QUALIFICATION.md. Independent security review and physical-board qualification remain separate gates; do not claim them complete from CI.

## K13 — Network lease recovery

**Current branch:** `network/k13-dhcp-rediscovery-2027-01-02`.

- After lease expiry or DHCPNAK, the resident network worker pauses TCP traffic and enters a bounded rediscovery state.
- Broadcast DHCPDISCOVER carries the client identity and a parameter request list. DHCPOFFER parsing validates the outstanding transaction and client identity, and extracts the offered address, server, lease, subnet, gateway and DNS values.
- The worker sends a selecting DHCPREQUEST, retries it with the same transaction, and falls back to repeated discovery if no valid offer is received. A matching DHCPACK is applied through the existing network WRITE capability and ABI 38 configuration update.
- Host regressions cover discovery and selection packet construction, offer validation, expiry transition and bounded discovery/request retries.

This branch does not yet add QEMU-injected lease expiry, DHCP address-conflict detection, DNS cache/retry policy, established TCP streams or general socket syscalls. Those remain separate qualification and implementation tasks. The change is not complete until Host, Quality, Zig and both ARM QEMU workflows pass on the exact PR head.

## CI and branch policy

Every milestone branch must be based on the live `main`, inspect current open PRs and CI, and preserve the Rust-kernel/Zig-userspace boundary. A pending, cancelled, skipped or incomplete workflow is not a pass. The merge handoff requires all current-head host tests/Clippy, formatting/quality, Zig userspace, AArch64 and ARMv7-A build/QEMU, required service/recovery markers, filesystem persistence and acceptance-matrix checks to complete successfully.

Keep ABI v1 and the established AArch64/ARMv7-A boot contracts compatible. Additive syscall behavior must preserve the existing zero-flag blocking semantics. Do not enable SMP or claim physical-device readiness from QEMU. The user performs all merges; no branch is merged by the implementation agent. Preserve the existing U-series/R-series work and report only tested functionality.
