# Release Readiness

<badge>NOT RELEASE READY</badge>

| Gate | Current state | Evidence required |
|---|---|---|
| Rust kernel remains authoritative | Implemented | Kernel build and source review |
| AArch64 kernel boot | Existing QEMU path | Current-branch QEMU PASS |
| ARMv7-A kernel boot | Existing QEMU path | Current-branch QEMU PASS |
| ELF validation | Implemented on branch; CI pending | Host tests and malformed-input tests |
| ELF segment loading | Not implemented | Executed ELF image in isolated address space |
| Independent process lifecycle | Partial, statically linked entries | QEMU spawn/wait tests; general process table still needed |
| IPC | Partial parent/child bounded queues | QEMU IPC round-trip tests |
| Dynamic address spaces | Not implemented | Isolation and mapping tests |
| Zig init execution | Not implemented | Serial proof from loaded Zig init |
| Filesystem mount/access | Not implemented end-to-end | Real rootfs read/write test |
| Storage/display/input/network drivers | Not implemented end-to-end | Device-backed QEMU tests |
| Integrated system image | Not implemented | Deterministic build and image validator |
| Security hardening | Partial | Isolation, syscall fuzzing and stress evidence |
| Performance baselines | Not measured | Reproducible benchmark reports |

A release may be declared ready only when all required gates are supported by current-commit evidence. Compilation alone is insufficient.
