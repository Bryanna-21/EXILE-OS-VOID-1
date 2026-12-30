# K9 — Integrated application, storage and network qualification

K9 is developed and reviewed as one integrated release-candidate milestone. This
document records the implementation and the limits that remain after this branch;
it is not a claim that the project is production-ready.

## File-backed application execution

The Rust kernel adds additive ABI v1 syscall 37, `SYS_EXEC_FILE`. It accepts a
bounded NUL-terminated VFS path, requires the caller's process-owned block-device
READ capability, reads at most the kernel's configured 256 KiB ELF image limit into
a kernel-owned staging buffer, validates the complete static ELF for the current
architecture, and creates a direct child with private user mappings and stack.

The staging buffer is guarded across preemption. No userspace pointer is passed to
the ELF loader, and no device capability is inherited by the new process. The
existing ELF validator continues to reject unsupported dynamic images, invalid
segments, writable-executable mappings and entries outside executable segments.

The resident runtime service receives an attenuated block READ capability. Its
application lifecycle backend launches VFS executables through syscall 37, polls
and records child exit, and terminates/reaps only direct children. Process handles
are full-width 64-bit generation-tagged PIDs.

Filesystem QEMU profiles create a minimal architecture-native ELF executable in
the retained test volume. The runtime service launches it and verifies a clean
exit on both AArch64 and ARMv7-A. The required marker is:

```text
NEBULA-APP: file-backed executable launch PASS
```

This proves the file-to-process path for a static test executable. It does not
establish dynamic linking, a complete application ABI, GUI application
functionality, or a general package catalog.

## Authenticated package format and installer

Package v2 uses the `NBLPKG2` header, bounded manifest and executable lengths,
payload CRC for corruption detection, and an Ed25519 signature over a domain
separator plus the complete header, manifest, executable and CRC. Validation
also checks the executable's ELF class, little-endian encoding, ET_EXEC type,
version and selected ARM machine.

The caller must supply a trusted 32-byte Ed25519 public key. The installer
validates the complete signed package before opening a storage transaction,
streams executable bytes in bounded chunks, and invokes rollback on stage or
commit failure. The backend contract explicitly requires staging to be separate
from the active package and commit to be an atomic metadata switch. A backend
that cannot guarantee that property must reject the operation.

This branch does not embed a publisher private key, invent a global trust root,
or claim a production persistent VFS installer backend. Trust-key provisioning,
persistent registry recovery and an end-to-end install/upgrade/uninstall UI remain
release work.

## VirtIO block flush barrier

The legacy VirtIO-MMIO block driver now reads the offered feature bitmap and
negotiates only `VIRTIO_BLK_F_FLUSH` (bit 9). When advertised, the driver issues
a real `VIRTIO_BLK_T_FLUSH` request through its DMA-authorized queue and checks
completion status. The filesystem storage adapter forwards flush to this request.
If the device does not advertise the feature, the adapter returns Unsupported;
it never reports a successful no-op as a durability barrier.

The QEMU harness requires the explicit marker:

```text
virtio-blk: flush barrier PASS
```

Flush support is not a filesystem journal. NebulaFS and FAT32 are not claimed to
be crash-atomic across arbitrary power loss, and the existing serialized polling
queue, ambiguous write outcome and recovery constraints remain.

## TCP protocol state

The Zig TCP module now includes a bounded active-open connection state machine:
SYN/SYN-ACK validation, peer tuple checks, sequence and acknowledgement windows,
ordered receive buffering, duplicate/out-of-order handling, FIN transitions,
TIME_WAIT expiry and a finite exponential retransmission budget. Host tests cover
handshake, stream delivery, close and timeout exhaustion.

The TCP module now has a bounded wire encoder and an Ethernet-II/IPv4/TCP packet-path codec. Host tests round-trip SYN/data frames through all three headers and validate both IPv4 and TCP checksums. This is a packet codec, not yet a live TCP transport: the connection state machine is not wired to the VirtIO RX/TX loop, socket syscalls, retransmission timers in the resident network service, congestion control, or QEMU end-to-end host tests.
The project must not advertise general TCP connectivity on this basis.

## Required K9 verification

The branch must pass all of the following on its exact PR head:

- Rust formatting, host tests and Clippy.
- Zig formatting and all host test steps, including network and runtime tests.
- AArch64 and ARMv7-A userspace builds.
- AArch64 and ARMv7-A kernel builds and QEMU boots.
- Negotiated block flush completion on both QEMU profiles.
- Existing GPU, network TX, block read and input fault-injection recovery checks.
- NebulaFS and FAT32 persistence profiles, including file-backed executable launch.
- The existing QEMU acceptance matrix and artifact upload.

A queued, pending, cancelled or stale run is not a passing result.

## Remaining release gates

K9 work in this branch advances the application execution path, authenticated
package format, flush barrier and TCP protocol core. It does not close every
release gate. Remaining work includes:

- A production persistent package-store backend with atomic activation, uninstall,
  rollback and reboot recovery; trusted publisher-key provisioning and rotation.
- Live TCP connection-state integration with the packet codec, socket ABI integration, plus DHCP lease renewal/rebinding
  and end-to-end QEMU network tests.
- Journaled or otherwise crash-consistent filesystem metadata and power-loss
  fault injection; storage multi-request queueing and stronger recovery tests.
- Long-duration scheduler, memory, IPC, VFS and service restart stress campaigns.
- Reproducible performance baselines and release-image boot/install verification.
- Independent security review and separate physical-device/SoC qualification.

QEMU validates the supported virtual platform only. SMP, IOMMU, physical NIC,
GPU, input and board-specific behavior are not implied.
