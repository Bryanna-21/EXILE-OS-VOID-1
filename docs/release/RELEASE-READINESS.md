# Release Readiness

**NOT RELEASE READY**

| Gate | State | Remaining evidence/work |
|---|---|---|
| Rust authoritative kernel, AArch64 + ARMv7-A | Implemented | Current-head hosted cross-build and QEMU evidence |
| ELF validation and page-backed PT_LOAD loading | Implemented | More adversarial ELF fuzzing and multi-process stress |
| User-mode execution of Zig init | Implemented | Current-head QEMU log with init marker |
| Process lifecycle and parent-child IPC | Partial | General process table, handles and capability policy |
| Dynamic memory | Partial | General multi-page mmap/unmap and address-space teardown |
| QEMU PL011 serial, FDT, GICv2, timer | Implemented | Broader interrupt and timer stress |
| VirtIO block sector reads | Implemented | Current QEMU init marker; add filesystem and write support |
| VirtIO network | Discovery only | Driver, packet I/O and end-to-end tests |
| VirtIO GPU/display | Discovery only | Framebuffer driver and visible output test |
| VirtIO keyboard/mouse | Discovery only | Input queue driver and userspace event delivery |
| Persistent service startup/recovery | Not implemented | Kernel-backed process launch and restart tests |
| Root filesystem | Not implemented | Real mount, read/write and recovery tests |
| NBI v1 packaging and integrity checks | Implemented | Runtime loader/boot integration; USTAR mount |
| Security hardening | Partial | Capability model, fuzzing and stress evidence |
| Performance baselines | Not measured | Reproducible benchmark runs with raw logs |

A release may be declared ready only after all mandatory end-to-end gates are supported by current-commit evidence. Compilation and packaging alone are insufficient.
