# K8 — Integration and Qualification

## Integrated runtime baseline

- Rust remains the authoritative `no_std` kernel for AArch64 and ARMv7-A; Zig U1 is built separately, embedded, validated as an ELF and executed in user mode.
- At boot, the kernel probes an attached VirtIO block device and mounts an existing validated NebulaFS v1 or FAT32 volume through `NebulaVfs`. FAT32 supports the tested superfloppy and MBR partition paths. Unknown or unformatted media is left unchanged.
- The Zig init process exercises the mounted root VFS through the user ABI: open/create, read, write, seek, close and directory enumeration.
- The existing QEMU baseline retains the dual-architecture boot checks and 15-configuration acceptance matrix. QEMU results do not imply SMP, GICv3 or physical-device support.

## Persistent-volume reboot qualification

The K8 QEMU workflow now uses a single retained disk image for each filesystem and executes a four-boot sequence:

1. AArch64 formats the disposable test image, mounts it and creates `/k6test` through user-mode file syscalls.
2. AArch64 boots again from the same image. Zig opens the existing file read-only and verifies the exact payload; it does not truncate or recreate it.
3. ARMv7-A mounts the same image and verifies the same persisted bytes.
4. ARMv7-A reboots from that image and verifies the bytes again.

The sequence runs independently for NebulaFS v1 and FAT32. Every persistence boot must emit the explicit `NEBULA-INIT: file persistence PASS` marker. The disk images and per-boot serial logs are retained in the QEMU workflow artifact for 14 days. This validates orderly reboot persistence and cross-architecture filesystem compatibility on QEMU virt; it is not a power-loss, write-cache durability or physical-media guarantee.

## VirtIO network TX/RX qualification

The kernel now binds the QEMU VirtIO-MMIO v1 network device through the driver registry. It negotiates the MAC feature, provisions bounded polling RX queue 0 and TX queue 1, and uses kernel-owned packet buffers with direction-checked software DMA mappings. A DHCPDISCOVER is transmitted and a matching DHCP OFFER is required before the device is marked active. Host tests validate the bounded DHCP packet builder/parser, and the ARM/QEMU workflow requires the `virtio-net: DHCP discover/offer PASS` marker on both supported architectures.

The DHCP OFFER is parsed into a fixed-layout lease (IPv4 address, prefix, gateway, DNS and MAC). The kernel grants embedded init a process-owned network capability with read/write rights and exposes the lease through additive ABI v1 syscall 26. ABI v1 syscalls 28/29 provide bounded Ethernet frame send and nonblocking receive. Kernel code copies packet bytes through validated user ranges and keeps DMA addresses, queue descriptors and buffers private. Each frame is capped at 1518 bytes and RX descriptors are recycled by the kernel. Zig init registers eth0, applies the lease, sends an ARP request for the gateway and validates the reply against its own MAC/IP. The ARM/QEMU workflow requires `NEBULA-INIT: network packet TX/RX PASS` on both architectures. This qualifies raw packet I/O and one ARP round trip on QEMU user networking, not sockets, TCP/UDP, DNS query transport, Wi-Fi or physical NIC support. The software DMA domain is not an IOMMU.

## UDP and DNS transport qualification

Zig userspace now builds bounded IPv4 packets, UDP datagrams with pseudo-header checksums, and DNS A queries. After resolving the DHCP-provided DNS server through an endpoint-checked ARP exchange, init sends an `example.com` A query to UDP port 53 and validates the matching response ID, source/destination addresses, ports, DNS response flags and at least one A answer. The QEMU boot workflow requires `NEBULA-INIT: DNS UDP transport PASS` on both AArch64 and ARMv7-A. Because the current boot harness launches two identical init ELFs for process-isolation checks while sharing one device RX queue, only the designated odd-PID init instance runs this network transaction, while the even-PID instance owns the single injected keyboard event. This prevents the test processes from stealing each other's ARP/DNS frames or competing for the one QEMU input event. This is a single bounded UDP/DNS transaction over the raw Ethernet ABI, not a general socket API, concurrent datagram delivery, TCP, DNS cache, retry engine or physical network qualification.

## Bounded UDP endpoint sockets

The Zig network service now owns a fixed-capacity UDP endpoint table with generation-checked handles, wildcard/specific-address binding, optional connected-peer filtering, bounded receive queues and explicit drop accounting. It copies validated IPv4/UDP payloads into per-socket storage and never exposes VirtIO descriptors or DMA addresses. Host tests cover bind conflicts, peer filtering, queue saturation, delivery, and stale-handle rejection. This is a userspace endpoint primitive layered over the existing raw-frame ABI, not a kernel socket syscall, concurrent network stack, TCP stream API, or physical-NIC qualification.

## VirtIO GPU 2D presentation qualification

The QEMU VirtIO-MMIO GPU is now bound through the driver registry. The kernel negotiates the legacy MMIO transport, validates the display mode, creates a bounded 2D resource, attaches a kernel-owned DMA-authorized backing buffer, assigns scanout 0, transfers the framebuffer and flushes the updated rectangle. A deterministic color-bar test pattern is presented during boot. The QEMU boot script requires the `virtio-gpu: 2D presentation PASS` marker on both AArch64 and ARMv7-A.

The Zig compositor now presents a complete 320x240 XRGB8888 logical surface through additive ABI v1 syscall 31. Only the designated odd-PID init receives a process-owned GPU write capability; child services do not inherit it. The kernel validates the complete user range, copies one bounded row at a time into the kernel-owned DMA backing, scales to the active scanout mode, and issues one transfer/flush after all rows are copied. Userspace never receives framebuffer addresses, DMA mappings, queue descriptors or MMIO access. The AArch64 and ARMv7-A QEMU boot scripts require the NEBULA-INIT compositor GPU presentation PASS marker. This is a bounded software-composition and 2D scanout path, not accelerated 3D, multiple displays, hotplug, cursor plane, physical-panel or power-management qualification.

## VirtIO input event delivery qualification

The QEMU VirtIO-MMIO v1 keyboard and pointer devices (device ID 18) are now bound through the driver registry. Each device receives a bounded eight-entry event queue backed only by kernel-owned, direction-checked DMA memory. The polling driver validates used-ring IDs and event lengths, recycles descriptors, and exposes validated Linux input events through additive ABI v1 syscall 27. Only embedded init receives the kernel-issued read-only input-device capability; user pointers are range-checked before event copy-out.

The Zig init self-test reads a real QEMU keyboard KEY_A press, submits it through the existing Zig input-service queue, and requires the `NEBULA-INIT: VirtIO input event PASS` marker. `run.sh` injects the deterministic key press through a private QEMU monitor socket, so both AArch64 and ARMv7-A boot checks exercise hardware-backed event delivery rather than discovery alone.

This is a bounded polling event path, not a complete input stack. It does not yet implement interrupt-driven queues, multitouch calibration/gesture recognition, hotplug, keyboard layout processing, pointer acceleration, complete focus/window integration, physical touchscreen or handset button drivers, or broad input fuzzing. Bounded per-device queue-fault recovery is added on this continuation branch. The software DMA domain is not an IOMMU.

## Runtime stress

The kernel self-test now repeats 16 parent/child IPC process lifecycles and checks that the free-frame count returns to its pre-test value. Existing 100-thread churn, user-copy fault containment, process isolation and QEMU acceptance checks remain enabled.

## Boot-time supervised service lifecycle qualification

The embedded init now exercises the production supervisor backend during every AArch64 and ARMv7-A QEMU boot. Only the odd-PID init instance runs the qualification; the other init instance skips it to avoid duplicate child trees. Three independent workers are started and reaped sequentially to fit the bounded process budget. ABI v1 syscall 6 preserves the kernel-resident built-in user-text path used by existing kernel selftests; other entries must fall inside an executable segment of the embedded init ELF, which is loaded as a private child image with a private stack. Additive syscall 30 returns the full-width generation-tagged parent PID, avoiding 32-bit truncation on ARMv7-A. The supervisor qualification runs before the filesystem availability check, so it also executes on a blank disk. Additive syscall 30 returns the full-width generation-tagged parent PID, avoiding 32-bit truncation on ARMv7-A. It does not inherit device capabilities; the kernel-created parent/child IPC grants remain the only service channel authority.

The init supervisor starts three dependency-ordered lifecycle workers, exchanges bounded start/readiness/stop messages over those channels, waits for each child, and verifies clean exit states. `run.sh` requires `NEBULA-INIT: supervised services PASS`. This proves real child code execution, sequential service registration, IPC, wait/reap and clean shutdown on both supported architectures. Dependency ordering and restart behavior are additionally covered by the supervisor host tests. The workers are intentionally short-lived qualification services; persistent service daemons, production launch manifests, crash-loop policy under QEMU, and device-specific service ownership remain future work.

## Additional bounded integration work in the K8 qualification branch

The K8 integration baseline includes three tested software components:

- A Zig service supervisor that binds the dependency/restart state machine to ABI v1 direct-child spawn, wait and IPC. The boot path now registers three lifecycle workers (runtime, input broker and system UI) and runs them sequentially from the odd-PID init instance, keeping peak child-process use within the QEMU process budget. Each worker runs from a separately loaded copy of the validated embedded init ELF, performs parent/child readiness and stop handshakes, and is reaped before the next worker starts. Dependency ordering and restart-policy behavior remain covered by supervisor host tests. The QEMU boot script requires the `NEBULA-INIT: supervised services PASS` marker on both architectures. These bounded workers qualify the process and IPC control path; they are not yet persistent production service implementations.
- A bounded window compositor that composes registered software surfaces into a validated 320x240 logical display surface, presents through ABI v1 syscall 31, and routes pointer focus to the topmost visible window. Host tests cover composition, backend presentation, hit testing and hidden-window handling; QEMU boot tests exercise the real capability-checked kernel-to-VirtIO-GPU path on both architectures. The display backing, DMA mappings and command queue remain kernel-owned.
- A generation-safe device recovery coordinator with explicit quiesce, retry backoff, reset/reinitialization states, bounded retry budgets, fatal-fault handling and stale-generation rejection. Rust host tests exercise successful recovery, retry exhaustion, fatal faults and replacement-device safety. Network, block and GPU recovery reset the transport before DMA revocation and rebuild their queues/resources. Input recovery is isolated per device. The dedicated QEMU qualification build injects network and block post-notify completion loss, GPU post-notify completion loss, and a malformed input used-ring completion; physical-device qualification remains open.

These components improve integration readiness but do not close the end-to-end service, display or hardware-recovery gates.

## Checked VirtIO transport reset handshake

All four active legacy MMIO v1 driver initializers (block, network, GPU and input) now use one shared kernel transport-reset routine. It validates the discovered MMIO range, transport magic, version and expected device ID, writes status zero, and polls the device status register with a fixed upper bound before queue setup proceeds. A device that does not acknowledge reset is rejected instead of allowing queue memory or DMA mappings to be reused while the transport may still be active.

This is a shared initialization/reinitialization safety gate. The network TX-timeout recovery path now invokes it to quiesce the transport before revoking DMA mappings and rebuilding queues. The block driver now has bounded request-timeout recovery: the kernel resets the transport before revoking DMA grants, rebuilds the polling queue, and does not replay an ambiguous timed-out read or write. GPU command-timeout recovery is wired and has deterministic QEMU fault-injection coverage. This branch adds bounded per-device input queue-fault recovery; deterministic input fault injection remains open. Reset timeout injection and physical-device behavior are not yet qualified.

## Bounded VirtIO network TX-timeout recovery

A failed userspace Ethernet send that reaches the driver's bounded TX completion timeout now enters the kernel recovery controller. The kernel quiesces the network transport through the checked status-zero handshake, revokes the old device DMA mappings only after reset acknowledgement, rebuilds the bounded RX/TX queues, and returns the controller to Active only after initialization succeeds. The controller permits at most two reset/reinitialization attempts for this fault episode and rejects stale or invalid state transitions.

The timed-out Ethernet frame is never replayed: its completion is ambiguous, so the original syscall returns failure even if device recovery succeeds. Userspace may submit a new frame after recovery. The implementation covers the single boot-discovered QEMU VirtIO network device and uses a bounded immediate retry; asynchronous backoff scheduling, DHCP lease renewal and service restart notification remain unimplemented. A dedicated QEMU qualification build suppresses observation of one post-notify TX completion, requires the network recovery path to reset/rebuild, and then sends a distinct new frame. This tests the ambiguous-completion policy without replaying the original frame.


## Bounded VirtIO block request-timeout recovery

A block read or write that reaches the driver's bounded completion timeout now enters the generation-safe recovery controller. The kernel makes the device unavailable, performs the checked status-zero transport reset, and revokes the queue/request/data/status DMA grants only after reset acknowledgement. It then reconstructs the bounded polling queue and returns the device to Active only after successful initialization. The controller permits at most two reset/reinitialization attempts; a failed reset or rebuild quarantines the device.

The original timed-out request is never replayed. In particular, a timed-out sector write may already have reached storage even though its completion was not observed; the syscall reports failure and userspace must not assume either success or rollback. A later independent request may proceed after successful recovery. This path is wired for the single boot-discovered VirtIO block device. A dedicated QEMU qualification build suppresses observation of a post-notify sector-read completion, verifies the caller buffer remains untouched on timeout, resets/rebuilds the queue, and completes a separate fresh read. This tests the read recovery path; write-timeout durability remains ambiguous and is not claimed.

## Remaining K8 qualification gaps

- ABI v1 now exposes bounded Ethernet frame send/receive through syscalls 28/29 to the init process's process-owned network read/write capability. QEMU init sends a gateway ARP request and validates the matching reply on both architectures. General socket management, TCP transport, concurrent UDP delivery, DNS caching/retries, DHCP renewal and physical NIC support remain outstanding.
- VirtIO GPU 2D presentation accepts a bounded logical compositor frame through capability-checked ABI v1 syscall 31; the kernel retains the framebuffer, DMA mappings and queue. Persistent window-management service integration, accelerated rendering, multiple displays, hotplug and physical display qualification remain outstanding; deterministic GPU timeout fault-injection qualification is implemented. VirtIO keyboard/pointer queues deliver a QEMU KEY_A event through ABI v1 syscall 27 and the Zig input-service queue. This continuation adds bounded per-device queue-fault recovery; interrupt-driven input, touch calibration, hotplug, complete input handling and physical input devices remain outstanding.
- The supervisor is now boot-integrated as a bounded three-worker lifecycle qualification on AArch64 and ARMv7-A. The kernel spawn syscall loads and validates the embedded ELF for each requested executable entry; IPC start/readiness/stop and wait/reap are checked in QEMU. This does not yet provide persistent production daemons, a production service manifest, or QEMU crash-restart qualification.
- The ABI has working process, IPC, block and file operations plus capability enumeration, inspection, close and restricted parent/child transfer. Kernel-controlled object creation/grant remains intentional; arbitrary userspace object creation and unrestricted service-channel creation are not exposed.
- The 16-cycle IPC stress is a bounded regression, not a comprehensive long-duration, multi-process or adversarial stress campaign. Dedicated QEMU recovery builds exercise post-notify timeout recovery for network TX and block read, plus malformed used-ring completion recovery for input, on both AArch64 and ARMv7-A. GPU command-timeout recovery remains covered by its deterministic post-notify injection. These tests qualify controlled failure paths on QEMU only; they do not establish real hardware fault behavior or physical-device qualification.
- Physical-device/SoC qualification, power management, real radios, display/input hardware, and independent security review remain outside the QEMU evidence.
- K7's software DMA guard is not an IOMMU; drivers remain trusted kernel code. SMP remains disabled.

**Status:** Partially implemented. Persistent filesystem reboot/cross-architecture tests, VirtIO DHCP and capability-checked raw Ethernet packet send/receive with a userspace ARP round trip, kernel-owned VirtIO GPU 2D presentation through the Zig software compositor, and QEMU keyboard input delivery are covered by repeatable QEMU qualification. The K8 baseline includes a boot-integrated but short-lived spawn/IPC/wait supervisor qualification and a generation-safe recovery controller. Dedicated QEMU qualification builds exercise deterministic GPU, network TX, block read and input used-ring fault recovery on both supported architectures. Persistent production service daemons, long-lived window-management service integration, general TCP/IP and concurrent socket delivery, complete input handling, broader stress and physical-device qualification remain outstanding. No production-ready claim is made.

## CI evidence

Validated K8 code commit: `cb5b74d2e1cdc13fd064d5d33f290b9ea2d642a3`.

| Workflow | Run | Result |
|---|---:|---|
| Host checks | `52133139141` | Passed: Rust formatting, host tests and Clippy |
| Quality | `52133139067` | Passed: Zig/Rust formatting and Zig host test suites |
| ARM build and QEMU boot | `52133139131` | Passed: AArch64/ARMv7-A builds and boots, NebulaFS/FAT32 reboot sequences, 15/15 QEMU matrix cases, artifact upload |
| Zig userspace U1 | `52133139137` | Passed: both architectures, U1–U10 host checks, ABI validation and ELF inspection |

The QEMU workflow artifact is `nebula-mobile-arm-qemu-52133139131`; it contains the retained test volumes and per-boot serial logs and expires after 14 days.


## Bounded VirtIO GPU command-timeout recovery

The GPU driver now retains its validated MMIO window and kernel-owned framebuffer identity so a command timeout can enter the shared generation-safe recovery controller. Recovery makes the scanout unavailable, performs the checked VirtIO-MMIO status-zero reset, and revokes queue/control/framebuffer DMA grants only after reset acknowledgement. It then rebuilds the control queue, re-creates the 2D resource, reattaches the backing store, restores scanout and validates transfer/flush before returning the device to Active. The ambiguous timed-out presentation is never replayed; the syscall returns failure, and a later independent frame may be submitted after recovery. Reset or rebuild failure leaves the device unavailable. The path is wired for the single boot-discovered QEMU VirtIO GPU. Deterministic QEMU qualification now arms a one-shot fault after the transfer command is published and notified, suppresses observation of its completion, and requires the kernel to report the timeout, reset the device, revoke old DMA mappings, rebuild the queue/resource/scanout, and return to an initialized state. The injected command is not replayed. This test is run on both AArch64 and ARMv7-A; it is compiled only when `NEBULA_GPU_TIMEOUT_TEST=1` is set during the build.


## Bounded VirtIO input queue-fault recovery

This continuation gives each discovered VirtIO input device an independent recovery slot. A malformed used-ring completion or DMA-authorization failure is recorded against that device while polling continues for the other device. The kernel marks the faulted device unavailable, performs the shared checked status-zero transport reset, and revokes that device's DMA mapping only after reset acknowledgement. It then reconstructs that device's bounded event queue, with at most two reset/reinitialization attempts. A reset or rebuild failure leaves only the affected device quarantined. Events are not fabricated or replayed across reset.

In the dedicated `GPU_TIMEOUT_TEST=1` qualification build, the first real KEY_A press arms a one-shot malformed used-ring completion for that same input device. The kernel must reject the invalid descriptor ID, record the device fault, reset before DMA revocation, rebuild the queue and resume polling. The input event that triggered the test is delivered before injection; the malformed completion does not synthesize or replay an event. The AArch64 and ARMv7-A QEMU workflow requires an explicit input-recovery PASS marker. Physical keyboard, pointer and touchscreen recovery remain unqualified.
