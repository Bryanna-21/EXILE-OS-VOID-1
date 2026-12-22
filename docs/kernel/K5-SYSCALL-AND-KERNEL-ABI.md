# K5 — Syscall ABI and Kernel Services

## Existing ABI surface

The kernel exposes ABI version 1 and fixed syscall numbers for yield, sleep, exit, ticks, UART write, process spawn/wait, bounded IPC, PID query, one-page data mapping, sector read and sector write. Architecture-specific entry paths use the existing AArch64 SVC and ARMv7 SVC conventions. The Zig userspace build and ABI consistency script remain part of hosted CI.

The kernel's bounded process message queues and generational handle table provide existing primitives for IPC and resource authorization. Parent/child relationship checks restrict the current process-message path.

## New user-copy enforcement

Syscall buffers now pass both the existing range policy and per-page translation permission checks. The kernel performs copy-in/copy-out through bounded kernel buffers for UART writes, block sector operations and IPC messages. Cross-page ranges are checked page by page, and read-only user mappings are rejected for copy-out.

## Limitations

- This is still a narrow ABI, not the complete process/thread/time/memory/device/capability syscall set in the mission.
- The handle table's transfer/rights/revocation primitives are not exposed through a complete syscall family.
- IPC is bounded and parent/child constrained; it has no blocking receive, general channel capabilities or cancellation.
- User copies are mapping-checked but do not yet use exception-table recovery for unexpected hardware faults.
- A complete stable Zig header/spec with structure size negotiation and comprehensive cross-architecture ABI conformance tests remains outstanding.

## Validation

The ABI version/constants check, Rust host tests, dual-architecture kernel build and QEMU Zig-init path passed in runs `51146523465`, `51146523440` and `51146523442`. Zig userspace U1 passed in run `51146523448`. Invalid pointer, permission, overflow and cross-page tests are being expanded.

**Status:** Partially implemented; ABI v1 exists, but K5 is not complete.
