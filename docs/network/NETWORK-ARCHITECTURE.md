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

The current Rust kernel has no network-device discovery, network driver, DMA interface, user packet-buffer mapping, interrupt delivery, socket syscall or IPC network-service ABI. The interface registry accepts descriptors from a future trusted enumerator; it does not probe hardware or fabricate a connected interface. No default interface is registered.

A backend callback is an integration seam, not proof of a device driver. Until a real backend is supplied, operations return an unavailable/error result.

## Routing and configuration

The route table performs longest-prefix selection and uses the lower metric to break equal-prefix ties. Static IPv4 configuration is accepted only for a registered interface. The current code does not implement DHCP, route discovery, address conflict detection, or kernel-enforced network permissions.

## Verification boundary

Unit tests validate values, bounds, packet framing, checksums and deterministic state. They do not transmit packets, establish Internet connectivity, verify QEMU virtio-net, or prove physical Ethernet/Wi-Fi support.
