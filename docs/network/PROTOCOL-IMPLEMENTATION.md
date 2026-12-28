# U7 — Protocol Implementation Status

## Implemented foundations

| Protocol | Current implementation | Explicit limit |
|---|---|---|
| Ethernet II | Bounded frame parser/encoder; ABI v1 packet send/receive (28/29) through kernel-owned VirtIO queues; QEMU ARP request/reply smoke test on both architectures | 1518-byte frame cap; no VLAN decoding, sockets or physical NIC qualification |
| ARP | Fixed-capacity neighbour cache, request encoder and endpoint-checked reply parser; live gateway ARP round trip on QEMU | No general neighbour discovery/aging engine, retries, conflict detection or unsolicited learning |
| IPv4 | Version, IHL, total length, header checksum and fragment rejection | No fragmentation/reassembly, ICMP, forwarding or packet transmit path |
| IPv6 | Base-header validation and payload bounds | Extension headers are rejected; no ND/RA, ICMPv6 or transport checksum integration |
| UDP | Header/length parsing and optional IPv4 pseudo-header checksum verification | No socket queues or datagram delivery |
| TCP | Header, data-offset and IPv4 pseudo-header checksum validation | No TCP connection state machine, handshake, retransmission, congestion control or stream sockets |
| DNS | Bounded response parsing for A answers | No query transport, resolver cache, search domains or full compressed-name expansion |
| Wi-Fi | Backend interface, scan/connect/disconnect states | No chipset driver, radio control, WPA supplicant or verified hardware |

## Deliberately absent

There is no complete TCP/IP stack, ICMP implementation, socket API, UDP/TCP delivery, packet scheduler, firewall, NAT, TLS, or working network utility executable. DHCP is currently a boot-time kernel exchange, not a lease-renewing userspace client. Raw Ethernet send/receive is bounded and capability-checked, but is not a socket API.

The parser modules are independent protocol components, not an end-to-end network stack. CRC/checksum validation is not cryptographic authentication.
