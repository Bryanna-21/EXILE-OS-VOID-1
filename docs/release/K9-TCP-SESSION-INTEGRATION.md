# K9 — TCP session integration

This milestone adds a bounded userspace active-open TCP session engine on top
of the existing Ethernet-II/IPv4/TCP codec and TCP connection state machine.

## Implemented

- Four fixed-capacity outbound sessions with generation-tagged handles.
- Active open creates a TCP SYN frame using caller-owned output storage.
- Received frames pass Ethernet, IPv4 and TCP parsing/checksum validation,
  then match the complete peer/local IP and port tuple and expected peer MAC.
- SYN-ACK completes the handshake and emits ACK; in-order peer data enters the
  existing bounded receive ring and receives an ACK.
- FIN close emits FIN/ACK. A caller-driven monotonic poll emits bounded SYN/FIN
  retransmissions and retires timed-out/TIME_WAIT sessions.
- The module owns no DMA buffers or device MMIO. The kernel's existing
  capability-checked raw packet syscalls remain the device boundary.

## Limits

This is an active-open TCP client engine, not a complete production TCP/IP
stack. It does not yet implement passive listen/accept, outbound stream data,
congestion control, selective acknowledgements, window scaling, TCP options,
or a kernel socket syscall ABI. A resident network service must still drive
the receive/transmit and timeout methods using the existing packet syscalls.
No general internet connectivity, physical NIC or production readiness claim
is made.

## Qualification

Host tests cover SYN creation, SYN-ACK/ACK handshake, ordered payload receive,
and bounded retransmission with stale-handle invalidation. The exact PR head
must also pass Zig formatting/tests, Rust checks, AArch64 and ARMv7-A userspace
builds, QEMU boots, persistence tests and the acceptance matrix.
