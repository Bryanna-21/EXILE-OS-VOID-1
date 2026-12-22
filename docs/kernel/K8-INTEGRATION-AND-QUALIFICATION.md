# K8 — Integration and Qualification

## Current integration

- Rust remains the authoritative no_std kernel for AArch64 and ARMv7-A.
- The kernel embeds and executes the separately built Zig init image in user mode.
- Existing process, IPC, storage-sector and syscall paths are retained.
- Host Rust tests, Rust formatting/lint, dual-architecture build/QEMU, and Zig userspace workflows passed on commit `9837a21aefca475c1f9e25581c1375c2de6dedd8`: Host `51146523440`, Quality `51146523465`, ARM build/QEMU `51146523442`, Zig userspace U1 `51146523448`.
- U-series and R-series branches are not modified by this kernel branch.

## Qualification gaps

The current system does not yet demonstrate a mounted root filesystem, operational network TX/RX, GPU presentation, input delivery, service-manager process supervision, complete capability syscalls, high-volume stress, device failure recovery or physical-device operation. The QEMU block write path now has a sector-1 read-back regression, passed on both architectures. Other end-to-end device and service gaps remain.

K8 requires repeatable full-system QEMU workloads and artifact/log retention beyond a successful compile or single boot.

**Status:** Partially implemented. No production-ready or physical-device qualification claim is made.
