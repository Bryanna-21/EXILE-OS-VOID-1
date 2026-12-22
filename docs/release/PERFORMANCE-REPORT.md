# Performance Report

**No release performance measurements have been captured for R1–R5.**

Do not infer performance from compilation, host tests or a successful boot.

## Measurement plan

Hosted QEMU runs must record:
- Kernel entry to scheduler-ready time.
- Kernel and user memory/frame usage at boot and under load.
- Context-switch and timer tick counts.
- Process spawn/exit latency and IPC round-trip latency.
- Filesystem throughput/latency once a real filesystem path exists.
- Display frame timing once a real display backend exists.
- Network throughput/latency once a real NIC driver and packet path exist.

Each result must include architecture, QEMU version, machine arguments, commit SHA, runner environment, sample count and raw logs. Unsupported measurements remain N/A.
