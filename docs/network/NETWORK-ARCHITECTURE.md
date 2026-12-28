# U7 — Network Architecture

## Layering

The Zig network foundation is deliberately split into small, host-testable modules:

- `types.zig`: MAC/IPv4/IPv6 values, interface registry, interface state and fixed-capacity route table.
- `ethernet.zig`: Ethernet-II frame encode/decode with bounded frame sizes.
- `arp.zig`: fixed-capacity IPv4 neighbour cache.
- `checksum.zig`: RFC 1071 one's-complement checksum.
- `ipv4.zig` and `ipv6.zig`: validated base-header parsing.
- `udp.zig` and `tcp.zig`: datagram/segment parsing and IPv4 pseudo-header checksum verification.
- `dns.zig`: bounded DNS response parsing for IPv4 A records.
- `service.zig`: interface configuration and route ownership.
- `wifi.zig`: driver/backend contract and connection state.

All registries have fixed capacities and do not allocate. Callers own packet buffers. Parsers return slices into the caller's packet; the packet must remain alive while those slices are used.

## Device boundary

The Rust kernel discovers VirtIO-MMIO devices through the validated FDT path and now binds a polling VirtIO-MMIO v1 network transport on QEMU virt. It provisions bounded RX/TX queues with kernel-owned, direction-checked software DMA mappings and qualifies packet transmission/reception with a DHCPDISCOVER/OFFER exchange. The Zig interface registry and protocol modules remain separate host-testable components; they are not yet wired to the kernel device backend. No general socket syscall, user packet-buffer mapping, or network-service IPC ABI exists.

The Zig-side backend callback remains an integration seam: the Rust VirtIO transport is currently exercised by the kernel's DHCP smoke test, but it does not yet export packet buffers or interface registration to Zig. Zig network-service operations therefore cannot transmit through this transport and remain unavailable until that userspace integration is implemented.

## Routing and configuration

The route table performs longest-prefix selection and uses the lower metric to break equal-prefix ties. Static IPv4 configuration is accepted only for a registered interface. The current code does not implement DHCP, route discovery, address conflict detection, or kernel-enforced network permissions.

## Verification boundary

Unit tests validate values, bounds, packet framing, checksums and deterministic state. They do not transmit packets, establish Internet connectivity, verify QEMU virtio-net, or prove physical Ethernet/Wi-Fi support.
