# Kernel Validation Matrix — K2 through K8

This matrix distinguishes code presence from verified runtime behavior. Update CI run references only after the corresponding run completes.

| Feature | Architecture/platform | Current evidence | Status |
|---|---|---|---|
| Managed frame pool | Host | Range, reservation, gap, ownership-lease tests; Host run 51146523440 | Implemented and host-tested |
| Multi-bank boot allocation | AArch64/ARMv7-A | FDT stores multiple banks; boot passes only first bank to pool | Partially implemented |
| Frame sharing leases | Host | Clone/release/ref-lifetime tests | Implemented; not wired to shared VM mappings |
| Dynamic page-table allocation | Both | Static per-slot tables remain | Not implemented |
| Leaf map/walk/unmap/protect | Both | Checked descriptor helpers wired to ELF page mapping; QEMU run 51146523442 | Implemented; constrained mapping path tested |
| User copy-in/copy-out | Both | Per-page PTE permission walk before bounded copies | Implemented but not fault-fixup safe |
| Kernel heap | Both | No general heap allocator | Not implemented |
| GICv2 dispatch | QEMU virt | Controller ack/EOI plus bounded handler registry and SPI enable/disable | Implemented; device handlers limited |
| GICv3 | QEMU/other | FDT classifies as unsupported | Not implemented |
| Monotonic time | Host + QEMU | Counter conversion tests; timer IRQ updates clock | Implemented; runtime accuracy pending |
| Deadline service | Host | Bounded schedule/cancel/expiry queue | Partially implemented |
| Deferred work | Host + kernel idle | Bounded queue and idle-path drain | Partially implemented |
| Scheduler blocking/wakeup | Host + kernel scheduler | State-machine methods and tests; Host run 51146523440 | Implemented; syscall wait queues not wired |
| Process lifecycle | QEMU virt | Spawn, exit, wait/reap, ELF frame cleanup | Implemented in constrained fixed slots |
| Stable syscall ABI v1 | Both + Zig init | ABI constants and existing syscall set | Partially implemented |
| Full capability syscall API | Both | Handle table primitive only | Not implemented |
| PL011 | QEMU virt | Serial logging and userspace marker | Operational |
| GICv2/timer | QEMU virt | Existing timer preemption/boot tests | Operational |
| VirtIO block read | QEMU virt | Sector read regression | Operational |
| VirtIO block write | QEMU virt | Sector-1 write/read-back marker on AArch64 and ARMv7-A; run 51146523442 | Operational on QEMU virt |
| VirtIO network | QEMU virt | Transport discovery | Discovery only |
| VirtIO GPU/display | QEMU virt | Transport discovery | Discovery only |
| VirtIO input | QEMU virt | Transport discovery | Discovery only |
| W^X and process permissions | Both | ELF validation and descriptor permission checks | Implemented in constrained mappings |
| Driver sandboxing/DMA isolation | Both | No complete mechanism | Not implemented |
| Full K8 qualification | QEMU | End-to-end gaps remain | Not implemented |

## CI evidence

Commit: `9837a21aefca475c1f9e25581c1375c2de6dedd8`

| Workflow | Run | Result |
|---|---:|---|
| Host checks | `51146523440` | Passed |
| Quality | `51146523465` | Passed |
| ARM build and QEMU boot | `51146523442` | Passed, including AArch64/ARMv7-A boot and acceptance matrix |
| Zig userspace U1 | `51146523448` | Passed |

A queued, pending, cancelled or in-progress workflow is not a pass. QEMU evidence applies only to the tested virtual platform and does not establish physical-device support.
