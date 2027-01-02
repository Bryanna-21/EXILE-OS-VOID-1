# U7 — Protocol Implementation Status

## Implemented foundations

| Protocol | Current implementation | Explicit limit |
|---|---|---|
| Ethernet II | Bounded frame parser/encoder; ABI v1 packet send/receive (28/29) through kernel-owned VirtIO queues; QEMU ARP and DNS transport smoke tests on both architectures | 1518-byte frame cap; no VLAN decoding or physical NIC qualification |\n| DHCP | Boot-time lease discovery plus resident Zig T1 renewal, T2 rebinding, ACK/NAK validation, expiry pause, broadcast DHCPDISCOVER, DHCPOFFER validation, selecting DHCPREQUEST and bounded request/discovery retries after expiry; ABI 38 applies a validated lease under network WRITE capability | No address-conflict detection or deterministic QEMU lease-expiry injection |
| ARP | Fixed-capacity neighbour cache, request encoder and endpoint-checked reply parser; live gateway and DNS-server ARP resolution on QEMU | No general neighbour discovery/aging engine, retries, conflict detection or unsolicited learning |
| IPv4 | Bounded header encoder plus version, IHL, total length, header checksum and fragment rejection | No fragmentation/reassembly, ICMP, forwarding or IPv6 transport |
| UDP | Bounded datagram encoder with IPv4 pseudo-header checksum, parser with checksum verification, and standards-permitted zero-checksum IPv4 retry; QEMU DNS request/response | No general socket table, port binding API, datagram queues or concurrent application delivery |
| TCP | Bounded active-open state machine, Ethernet/IPv4/TCP codec, resident-service RX/TX and timeout integration; QEMU live SYN/RST and stale-session retirement check | No application stream-write, listen/accept, congestion control, general socket syscall API or established external stream qualification |
| DNS | Bounded A-query encoder and response parser; QEMU userspace sends an A query to the DHCP-provided DNS server and validates a matching answer | No resolver cache, search domains, full compressed-name expansion, retries or TCP fallback |
| Wi-Fi | Backend interface, scan/connect/disconnect states | No chipset driver, radio control, WPA supplicant or verified hardware |

## Deliberately absent

There is still no complete TCP/IP stack, ICMP implementation, general-purpose socket API, TCP application data-stream service, packet scheduler, firewall, NAT, TLS, or working network utility executable. Initial DHCP discovery remains in the boot path. After an established lease expires or is NAKed, the resident Zig worker pauses ordinary network traffic, broadcasts DHCPDISCOVER, validates a matching DHCPOFFER, sends a selecting DHCPREQUEST, retries discovery/request at bounded intervals, and applies a matching DHCPACK through the capability-checked network configuration syscall. This recovery path is host-tested; deterministic QEMU lease-expiry injection and address-conflict detection remain open. The default QEMU lease is long, so live T1/T2 exchange is covered by host packet/state tests rather than a timed QEMU expiry run. UDP/DNS has a bounded single-transaction path over capability-checked raw Ethernet, not a general socket API.

The protocol modules are bounded components, not a production network stack. CRC/checksum validation is not cryptographic authentication. QEMU user networking does not establish physical NIC, Wi-Fi, internet availability, or handset readiness.
