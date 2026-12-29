# Kernel / Userspace ABI — version 1

This document records the implemented ABI in src/kernel.rs and the AArch64/ARMv7-A trap frames. Syscall constants and fixed-width structures are mirrored in zig/user/abi.zig and checked by scripts/check-user-abi.py.

## SVC register convention

| Item | AArch64 | ARMv7-A |
|---|---|---|
| syscall number | x8 | r7 |
| argument 0 | x0 | r0 |
| argument 1 | x1 | r1 |
| trap instruction | svc #0 | svc #0 |

Return values follow the architecture wrapper's 64-bit ABI convention. The kernel error sentinel is 0xffffffffffffffff.

## Implemented syscall numbers

| Number | Name | Purpose |
|---:|---|---|
| 0 | ABI_VERSION | Returns ABI version 1 |
| 1–5 | YIELD, SLEEP, EXIT, TICKS, WRITE | Scheduling, process exit, ticks and bounded PL011 output |
| 6–10 | SPAWN, WAIT, SEND, RECV, GETPID | Child lifecycle, bounded parent/child IPC and process identity |
| 11–12 | MMAP, MUNMAP | Bounded per-process user data mapping interface |
| 13–14 | BLOCK_READ_SECTOR, BLOCK_WRITE_SECTOR | Capability-checked 512-byte block sector I/O |
| 16–21 | FILE_OPEN, FILE_READ, FILE_WRITE, FILE_SEEK, FILE_CLOSE, FILE_READ_DIR | Process-owned VFS file operations |
| 22–25 | CAP_ENUM, CAP_INFO, CAP_CLOSE, CAP_TRANSFER | Capability enumeration, inspection, close/revoke and restricted rights-attenuating transfer |
| 26 | NET_CONFIG | Returns the fixed-layout DHCP/network configuration to an authorized process |
| 27 | INPUT_READ | Returns one validated kernel-polled VirtIO input event |
| 28–29 | NET_SEND, NET_RECV | Bounded Ethernet frame send and nonblocking receive |
| 30 | GETPPID | Returns the full-width generation-tagged parent PID |
| 31 | GPU_PRESENT | Submits a bounded logical compositor frame to kernel-owned VirtIO-GPU backing |

## Fixed-width structures and bounds

- FileIoRequest: 16-byte C-layout structure with 64-bit user buffer and length.
- CapabilityInfo: 16-byte C-layout handle/rights/object-type record.
- CapabilityTransfer: 16-byte target-PID/rights/reserved record.
- NetworkConfig: 24-byte fixed-layout address/prefix/gateway/DNS/MAC record.
- InputEvent: 12-byte fixed-layout device/type/code/value record.
- DirectoryEntry: 32-byte record with a 24-byte name buffer.
- IPC message: 68-byte record with a 32-bit length and 64-byte payload.
- Ethernet frame: maximum 1518 bytes.
- GPU frame: 320x240 XRGB8888, 307200 bytes.
- UART write: maximum 128 bytes.
- File transfers and paths are bounded by the kernel VFS contract.

## Ownership and security

- User ranges are checked against process mappings and permissions; kernel-owned staging buffers are used for block/file/network operations.
- File descriptors and device capabilities are process-owned. Exit/fault cleanup revokes owned resources.
- Device authority is not implicitly inherited by child processes.
- Userspace never receives raw MMIO addresses, VirtIO queue descriptors or DMA mappings.
- Child spawn retains the built-in self-test path and otherwise loads a private child copy of the validated embedded init ELF. Arbitrary user-supplied ELF buffers and general package execution are not exposed.
- Capability creation/grant remains kernel-controlled; transfer is restricted to policy-approved direct parent/child relationships.

## Compatibility

ABI v1 syscall numbers and structure layouts must remain stable. Additive behavior must be mirrored in Rust and Zig and tested on AArch64 and ARMv7-A. QEMU evidence does not imply physical-device support.
