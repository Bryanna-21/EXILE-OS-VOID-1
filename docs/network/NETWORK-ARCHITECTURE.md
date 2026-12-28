# U7 — Network Architecture

## Layering

The Zig network foundation is deliberately split into small, host-testable modules:

- `types.zig`: MAC/IPv4/IPv6 values, interface registry, interface state and fixed-capacity route table.
- `ethernet.zig`: Ethernet-II frame encode/decode with bounded frame sizes.
- `arp.zig`: fixed-capacity IPv4 neighbour cache plus bounded ARP request encoding and reply validation.
- `checksum.zig`: RFC 1071 one's-complement checksum.
- `ipv4.zig` and `ipv6.zig`: validated base-header parsing.
- `udp.zig` and `tcp.zig`: datagram/segment parsing and IPv4 pseudo-header checksum verification.
- `dns.zig`: bounded DNS response parsing for IPv4 A records.
- `service.zig`: interface configuration and route ownership.
- `wifi.zig`: driver/backend contract and connection state.

All registries have fixed capacities and do not allocate. Callers own packet buffers. Parsers return slices into the caller's packet; the packet must remain alive while those slices are used.

## Device boundary

The Rust kernel discovers VirtIO-MMIO devices through the validated FDT path and binds a polling VirtIO-MMIO v1 network transport on QEMU virt. It provisions bounded RX/TX queues with kernel-owned, direction-checked software DMA mappings. Boot performs DHCPDISCOVER/OFFER and parses the lease into an address, prefix, gateway, DNS server and MAC address. The kernel grants embedded init a process-owned network capability with read/write rights for packet I/O and read access to the fixed-layout lease.

ABI v1 syscalls 28 and 29 provide bounded Ethernet frame send and nonblocking receive. The kernel copies packet bytes through validated user ranges; user processes never receive DMA addresses or queue descriptors. Each frame is capped at 1518 bytes, RX descriptors are recycled by the kernel, and the driver remains serialized on the current single-core polling path. Zig init registers eth0, applies the DHCP lease, sends an ARP request for its gateway and validates the reply addressed to its own MAC/IP. The QEMU boot check requires the NEBULA-INIT: network packet TX/RX PASS marker on AArch64 and ARMv7-A.

This proves bounded raw Ethernet packet I/O and one ARP round trip on QEMU user networking. It does not provide sockets, UDP/TCP connection or stream APIs, DNS query transport, Wi-Fi, firewall policy, interrupt-driven queues, arbitrary DMA mappings or physical NIC support. The software DMA domain is not an IOMMU.

## Routing and configuration

The route table performs longest-prefix selection and uses the lower metric to break equal-prefix ties. Static and DHCP configuration are accepted only for registered interfaces; the DHCP lease installs the default route and DNS server when provided. Lease renewal, route discovery, address conflict detection, DNS query transport, and kernel-enforced per-socket network permissions are not implemented.

## Verification boundary

Unit tests validate values, bounds, packet framing, checksums and deterministic state. They do not transmit packets, establish Internet connectivity, verify QEMU virtio-net, or prove physical Ethernet/Wi-Fi support.
