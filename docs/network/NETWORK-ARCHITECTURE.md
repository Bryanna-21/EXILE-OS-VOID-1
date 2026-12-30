# U7 — Network Architecture

## Layering

The Zig network foundation is split into bounded, host-testable modules:

- `types.zig`: MAC/IPv4/IPv6 values, interface registry, interface state and fixed-capacity route table.
- `ethernet.zig`: Ethernet-II frame encode/decode.
- `arp.zig`: bounded neighbour cache, ARP request encoding and reply validation.
- `checksum.zig`: RFC 1071 one's-complement checksum.
- `ipv4.zig` and `ipv6.zig`: validated base-header parsing.
- `udp.zig` and `tcp.zig`: datagram/segment parsing and IPv4 pseudo-header checksum verification.
- `dns.zig`: bounded DNS A-record response parsing and query construction.
- `socket.zig`: fixed-capacity UDP endpoint table with generation-checked handles, bind conflict checks, optional peer filtering, bounded receive queues and drop accounting.
- `service.zig`: interface configuration and route ownership.\n- `dhcp.zig`: bounded DHCPREQUEST renewal/rebinding packet generation, ACK/NAK validation and T1/T2/expiry state.
- `wifi.zig`: driver/backend contract and connection state only.

All registries have fixed capacities and do not allocate. Callers own packet buffers; parser slices remain valid only while the original packet remains alive.

## QEMU device path

The Rust kernel discovers VirtIO-MMIO devices through the validated FDT path and binds a polling VirtIO-MMIO v1 network transport on QEMU virt. It provisions bounded RX/TX queues with kernel-owned, direction-checked software DMA mappings. Boot performs the initial DHCP discovery/offer parse and retains the lease duration and server identifier with the address configuration. The kernel grants embedded init a process-owned network capability. The resident Zig worker tracks T1/T2/expiry, sends unicast renewal and broadcast rebinding requests, validates DHCPACK/NAK replies, and updates the kernel lease through ABI syscall 38, which requires network WRITE authority.

ABI v1 syscalls 28 and 29 provide bounded Ethernet frame send and nonblocking receive. User processes never receive DMA addresses or queue descriptors. Each frame is capped at 1518 bytes; the driver is serialized on the current single-core polling path. Zig init registers eth0, applies the DHCP lease, sends a gateway ARP request and validates the reply.

The QEMU path also performs a single bounded DNS A query over UDP using the DHCP-provided DNS server after endpoint-checked ARP resolution. The QEMU boot check validates the matching response. This is not a general-purpose DNS resolver.

## UDP endpoints and limitations

The Zig network service provides a bounded UDP endpoint table over validated IPv4/UDP payloads. It is a userspace primitive and host-tested; it is not a kernel socket syscall, concurrent socket scheduler or TCP stream implementation.

The K10 resident network worker now drives the bounded active-open TCP session manager from its Ethernet RX loop, emits ACK/retransmission frames through the capability-checked TX syscall, and retires sessions on peer RST or timeout. QEMU qualifies a real SYN/RST exchange with the gateway on both architectures. This is control-packet integration only: no established external stream test, application stream-write, listen/accept or general socket syscall API is claimed. Wi-Fi drivers, full DHCP rediscovery after expiry, route discovery, address conflict detection, DNS caching/retries, firewall policy, interrupt-driven queues, arbitrary DMA mappings and physical NIC support remain open. Network TX-timeout recovery is wired through checked transport reset and queue rebuild, but deterministic network timeout injection remains open. The software DMA domain is not an IOMMU.

## Verification boundary

Unit tests validate bounds, packet framing, checksums and state. QEMU tests establish the specific DHCP, ARP and DNS transactions described above; they do not establish general Internet connectivity or physical Ethernet/Wi-Fi support.


## TCP wire packet codec (K9 continuation)

The TCP protocol module can encode a bounded 20-byte-header segment with an
IPv4 pseudo-header checksum. The packet-path codec wraps and validates
Ethernet-II, IPv4 and TCP headers using caller-owned buffers. Host tests cover
tuple/sequence/flags/payload round trips and checksum rejection. This codec is
not yet attached to the live VirtIO network polling loop or exposed as a socket
syscall; the TCP state machine remains a separately tested protocol component.


## K10 live TCP service path

The resident network worker retains the validated DHCP address and gateway MAC, validates Ethernet-II and IPv4 framing, dispatches TCP frames to the bounded session manager, transmits generated ACK/retry frames through ABI v1 packet syscalls, and services session deadlines. Peer RST and local timeout retire generation-tagged sessions. The QEMU service-test build requires the live SYN/RST marker on AArch64 and ARMv7-A. This is not yet a general TCP socket service or application data-stream implementation.
\n\n## K11 DHCP lease resilience\n\nThe boot DHCP parser retains lease seconds and server identifier. The network worker uses the kernel's 100-Hz tick source to enter T1 renewal at one-half lease duration and T2 rebinding at seven-eighths, with a ten-second retry interval. DHCPACK is checked against the pending transaction and client MAC; the kernel accepts the replacement configuration only through syscall 38 with network WRITE capability and the same NIC MAC. DHCPNAK or expiry pauses TCP work rather than using a stale address. Full discovery/reacquisition after expiry and deterministic QEMU lease-time acceleration remain open.\n