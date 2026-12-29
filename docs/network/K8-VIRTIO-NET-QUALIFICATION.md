> **Historical K8 network bring-up snapshot:** This document records the first DHCP TX/RX milestone. Later K8 work adds capability-checked Ethernet frame syscalls, ARP/DNS qualification, bounded UDP endpoints and network timeout recovery. See NETWORK-ARCHITECTURE.md and K8-INTEGRATION-AND-QUALIFICATION.md for current limits.

# K8 VirtIO network TX/RX qualification

## Scope

This tranche adds a real polling VirtIO-MMIO v1 network transport to the QEMU `virt` kernel path for both AArch64 and ARMv7-A. It does not claim a general-purpose network stack or physical NIC support.

## Implemented transport

- Negotiates only the VirtIO network MAC-address feature and validates the device identity/version.
- Configures bounded legacy RX queue 0 and TX queue 1.
- Uses statically owned kernel packet buffers and explicit software DMA-domain mappings with direction checks.
- Validates completion identifiers and lengths before consuming received data; RX descriptors are recycled after each completion.
- Sends a bounded Ethernet/IPv4/UDP DHCPDISCOVER and requires a matching DHCP OFFER with the same transaction ID.
- Binds and activates the device through the existing driver registry only after successful transport setup and the QEMU DHCP round trip.
- QEMU boot now requires the explicit `virtio-net: DHCP discover/offer PASS` marker.

## Validation boundary

Host tests cover DHCP packet construction, IPv4 header checksum generation, bounded parsing and transaction-ID matching. The ARM/QEMU workflow exercises the real TX/RX virtqueues against QEMU user-mode networking on both supported CPU architectures.

This is a transport smoke test, not a production network service. The kernel does not yet expose sockets, packet-buffer syscalls, DHCP configuration to userspace, a general IP stack, TCP/UDP sockets, TLS, Wi-Fi, or a network-service IPC contract. The Zig protocol modules remain host-testable components and are not yet connected to this device backend. Polling queues are single-core and do not provide interrupt-driven throughput or SMP safety. The software DMA domain is not an IOMMU.

**Status:** VirtIO Ethernet TX/RX and a real DHCP request/offer round trip are qualified on QEMU virt. Full K8 networking integration and physical-device qualification remain incomplete.
