# K10 — Live TCP network-service integration

K10 connects the K9 bounded TCP session manager to the resident Zig network
service while preserving the Rust kernel as the authority for device access,
DMA ownership and capability enforcement.

## Implemented in this branch

- The resident network worker retains the validated DHCP configuration and
  gateway MAC learned from its checked ARP exchange.
- The worker continuously polls the kernel's capability-checked Ethernet RX
  syscall, filters validated Ethernet-II/IPv4 packets, and sends only TCP
  packets through the bounded TCP session manager.
- TCP-generated ACK and retransmission frames are sent through the existing
  capability-checked Ethernet TX syscall. No userspace DMA, queue descriptor,
  MMIO or framebuffer access is introduced.
- Session reset and timeout paths retire their generation-tagged slot and
  invalidate stale handles. Bounded counters distinguish peer RST from local
  retry exhaustion.
- The QEMU service qualification performs a real active-open SYN to a
  deliberately unused gateway TCP port and requires the peer RST to return
  through VirtIO RX, packet validation and session retirement on AArch64 and
  ARMv7-A.
- The normal service loop continues to process lifecycle IPC, heartbeats and
  graceful shutdown while servicing network packets and session deadlines.

## Qualification marker

```text
NEBULA-NET: live TCP RST handling PASS
```

This proves the resident service's live outbound SYN / inbound RST packet path
and bounded session cleanup. It does not prove an established TCP stream to an
external server.

## Explicit limits

- The TCP client is active-open only. There is no listen/accept, application
  stream-write API, general socket syscall ABI, congestion control or full
  TCP option support.
- The QEMU test validates a controlled closed-port RST exchange, not arbitrary
  internet connectivity or application-level TCP data transfer.
- DHCP remains boot-time discovery; lease renewal, rebinding and expiry
  handling are still release work.
- Wi-Fi, physical NICs, SMP, IOMMU enforcement and physical-board qualification
  are not claimed.

## Required validation

The exact PR head must pass Rust formatting, host tests and Clippy; Zig
formatting and host tests; AArch64 and ARMv7-A userspace/kernel builds; both
QEMU boots with the new TCP marker; existing GPU/network/block/input recovery
tests; NebulaFS and FAT32 persistence; file-backed application execution; and
the complete QEMU acceptance matrix.

A pending, skipped, cancelled or stale workflow is not a passing result.
