# Kernel / Userspace ABI — version 1

This document records the ABI verified in `src/kernel.rs`,
`src/arch/a64.rs`, and `src/arch/a32.rs`. It does not define future syscalls.

## SVC register convention

| Item | AArch64 | ARMv7-A |
|---|---|---|
| syscall number | x8 | r7 |
| argument 0 | x0 | r0 |
| argument 1 | x1 | r1 |
| return value | x0 (64-bit) | r1:r0 (64-bit EABI result) |
| trap instruction | `svc #0` | `svc #0` |

## Implemented calls

| Number | Name | Arguments | Result / behavior |
|---:|---|---|---|
| 1 | YIELD | none | Schedule another task |
| 2 | SLEEP | ticks in arg0 | Block current task for at least one tick |
| 3 | EXIT | exit code in arg0 | Mark current task dead and reschedule |
| 4 | TICKS | none | Current scheduler tick count |
| 5 | WRITE | pointer in arg0, length in arg1 | Write accepted bytes to PL011 UART |

The kernel error sentinel is `u64::MAX`. WRITE rejects zero-length requests,
requests longer than 128 bytes, and pointers not wholly contained in the
current task's user-text or user-stack mapping. The current implementation
does not provide a general user buffer mapping operation.

## Deliberate non-contracts

There is no implemented syscall for process creation, memory mapping,
allocation, file operations, IPC, device discovery, graphics, networking,
or package management. No Zig wrapper is added for a syscall that the kernel
does not implement.

## Compatibility

The constants and tests in `zig/user/abi.zig` mirror the kernel's current
syscall values. Any future ABI extension must update the Rust kernel, Zig
bindings, and cross-architecture tests together.
