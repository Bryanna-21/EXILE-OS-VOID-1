# U7 — Protocol Implementation Status

## Implemented foundations

| Protocol | Current implementation | Explicit limit |
|---|---|---|
| Ethernet II | Bounded frame parser/encoder and EtherType validation | No device transmit/receive path; VLAN tags are not decoded |
| ARP | IPv4-to-MAC neighbour cache | No ARP request/reply packet engine or timeout/eviction policy |
| IPv4 | Version, IHL, total length, header checksum and fragment rejection | No fragmentation/reassembly, ICMP, forwarding or packet transmit path |
| IPv6 | Base-header validation and payload bounds | Extension headers are rejected; no ND/RA, ICMPv6 or transport checksum integration |
| UDP | Header/length parsing and optional IPv4 pseudo-header checksum verification | No socket queues or datagram delivery |
| TCP | Header, data-offset and IPv4 pseudo-header checksum validation | No TCP connection state machine, handshake, retransmission, congestion control or stream sockets |
| DNS | Bounded response parsing for A answers | No query transport, resolver cache, search domains or full compressed-name expansion |
| Wi-Fi | Backend interface, scan/connect/disconnect states | No chipset driver, radio control, WPA supplicant or verified hardware |

## Deliberately absent

There is no complete TCP/IP stack, ICMP implementation, DHCP client, socket API, packet scheduler, packet queue, firewall, NAT, TLS, or working network utility executable. The Rust kernel does not expose the device, buffer, socket or IPC primitives needed to provide these honestly.

The parser modules are independent protocol components, not an end-to-end network stack. CRC/checksum validation is not cryptographic authentication.
