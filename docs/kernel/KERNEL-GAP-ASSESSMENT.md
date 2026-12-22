

---

## 10. Updated implementation evidence — K2/K3 branch

The original K0 audit above remains a historical assessment of its stated baseline. The verified main baseline for the accelerated K2–K8 programme is `16b91784d0c4b12752161edeb9e9d618c36f8d82`; the implementation branch is `kernel/k2-k8-accelerated-completion`.

Since the historical audit, main contains the K1 FDT/boot hardening, process/ELF/IPC/handle foundations, managed frame-pool module, VirtIO block sector read/write code and Zig init integration. The current branch further adds:

- Owner-bound generational frame leases, shared lease reference lifetime and process ELF frame reclamation through leases.
- Checked AArch64 and ARMv7 leaf mapping, walk, unmap, permission update and TLB invalidation paths.
- Per-page user access permission validation and bounded syscall copy-in/copy-out.
- GICv2 shared interrupt enable/disable and a bounded kernel interrupt registry.
- Monotonic time conversion, deadline queue, deferred work queue and scheduler blocked/wake state.

These additions do not close the historical gaps for dynamic page-table allocation, kernel heap, fault-fixup copies, multi-bank boot mapping, GICv3, complete synchronization, full capability syscalls, generic driver model, operational network/GPU/input or production qualification. See K2–K8 milestone notes and KERNEL-VALIDATION-MATRIX.md for the current feature-by-feature status. CI results must be attached only after runs complete.
