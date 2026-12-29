# Nebula Mobile Rust Kernel — K0 Gap Assessment

Audit base: main at 024e2463e93d2b19d42f6c87e620748598336457 (K1 branch starting point)
Assessment branch: kernel/k0-rust-gap-assessment
Scope: complete recursive tree, Rust source, assembly, linkers, scripts, workflows, tests and documentation.
This is an archival K0/K1 baseline audit with later historical update notes, not a current source-of-truth inventory. It is superseded by the K2–K8 implementation roadmap, K8 qualification report and current-head CI. It is a source and CI-record audit, not a fresh local build or physical-device validation.

## 1. Executive summary

The baseline is a real, small Rust no_std kernel for AArch64 and ARMv7-A. It contains boot entry code, exception vectors, basic MMU setup, a bitmap physical-frame allocator, a fixed-slot scheduler, a narrow syscall surface, user-mode test payloads, and QEMU-specific PL011/GICv2 support.

It is not yet a general-purpose mobile kernel. It assumes QEMU virt, a fixed RAM base and UART address, GICv2, one executing CPU and a constrained contiguous memory model. It has no general heap, dynamic VM API, independent executable loader, filesystem, IPC, capabilities, driver manager, or phone hardware drivers.

## 2. Complete repository inventory

The audited main tree contains:
- Package/build: Cargo.toml, Cargo.lock, build.rs, build.sh.
- Core Rust library: src/lib.rs, src/fdt.rs, src/frame.rs, src/pt.rs, src/pt32.rs, src/sched.rs, src/uaccess.rs.
- Kernel binary: src/main.rs, src/kernel.rs, src/virt.rs, src/selftest.rs.
- Architecture: src/arch/a64.rs, src/arch/a32.rs, src/arch/a64_boot.S, src/arch/a32_boot.S, src/arch/a64_user.S, src/arch/a32_user.S.
- Linkers: linker-a64.ld, linker-a32.ld.
- Tests and fixtures: tests/host.rs, tests/virt-gicv2.dtb, tests/virt-gicv2-1g-4cpu.dtb, tests/virt-gicv3.dtb.
- Scripts: build.sh, run.sh, matrix.sh.
- CI: .github/workflows/host-checks.yml and .github/workflows/arm-qemu.yml.
- Historical evidence: logs/*, VERIFICATION.md, SHA256SUMS, prebuilt/Image-aarch64 and prebuilt/zImage-armv7.

The separate migration/zig-dual-arch-foundation branch adds build.zig, zig/host_tests.zig, zig/kernel/entry.zig and docs/ZIG-MIGRATION.md. That branch is experimental, separate from main, and is not production Rust-kernel functionality. It is preserved unchanged.

## 3. Implemented and verified (bounded claims)

| Area | Files | Evidence | Boundary |
|---|---|---|---|
| Host-testable core | src/lib.rs, tests/host.rs | VERIFICATION.md records 17/17 host tests; main host-checks CI passed at audit base | Tests are in-repository, not independent review |
| FDT subset parser | src/fdt.rs, tests/host.rs | Real QEMU DTB fixtures, truncation and bit-flip tests; historical host result | Not a full FDT implementation |
| Frame allocator | src/frame.rs, tests/host.rs | Allocation/free, exhaustion, fragmentation, reserve and double-free tests | Bitmap over one caller-supplied contiguous range |
| Descriptor encoders | src/pt.rs, src/pt32.rs, tests/host.rs | Selected AArch64 and ARMv7 descriptor assertions | Not a complete VM subsystem |
| Scheduler state machine | src/sched.rs, tests/host.rs | Priority, round-robin, sleep/wake, slot reuse; historical on-boot tests | Fixed slots and single CPU |
| User-range predicate | src/uaccess.rs, tests/host.rs | Bounds, overflow and length tests | Not safe copyin/copyout |
| Dual-arch QEMU path | src/arch/*, linkers, scripts, CI | ARM build/QEMU workflow passed on main audit commit | QEMU only |
| Runtime self-tests | src/selftest.rs, src/arch/*_user.S | VERIFICATION.md records 31/31 on both architectures | Selected scenarios only |

## 4. Implemented but not adequately tested

| Area | Files | Required verification |
|---|---|---|
| Boot handoff and exception-level transition | src/arch/a64_boot.S, src/arch/a32_boot.S | More bootloader conventions, EL2/HYP edge cases, cache coherency and SoC firmware |
| Trap save/restore | both boot assembly files and architecture Rust files | ABI register preservation, nested exceptions, alignment and IRQ preemption |
| MMU activation and slot templates | src/arch/a64.rs, src/arch/a32.rs, src/pt.rs, src/pt32.rs | Translation walk, mapping boundaries, TLB and full permission matrix |
| Architectural timers | architecture Rust files, src/kernel.rs | Long-run, wrap, missed tick, frequency and physical timer routing |
| PSCI | architecture Rust files, src/kernel.rs | Real firmware conduit and return-code coverage |
| Fault handling | src/kernel.rs, architecture trap handlers, src/selftest.rs | Full syndrome classification, invalid syscall cases and fault containment |

## 5. Partially implemented

| Subsystem | Files | Existing behavior | Missing behavior |
|---|---|---|---|
| Device-tree discovery | src/fdt.rs, src/kernel.rs | One RAM region, CPU count, PSCI method, constrained GIC node | Reserved-memory/memreserve, ranges translation, multiple banks, node status, interrupt-parent/phandles, robust reg tuples, GICv3 redistributor discovery |
| Physical memory | src/frame.rs, src/kernel.rs | Bitmap allocator after image; DTB reservation | Multiple banks, holes, reserved regions, MMIO exclusion, zones, ownership metadata, exhaustion policy |
| Virtual memory | src/pt.rs, src/pt32.rs, src/arch/a64.rs, src/arch/a32.rs | Static identity maps and per-slot tables; kernel/user text and one user stack page | Dynamic map/unmap/protect, page-table allocation, address-space lifecycle, guard pages, ASIDs and teardown |
| Processes/threads | src/kernel.rs, src/sched.rs, architecture files | Fixed thread slots, kernel threads, linked-in user entry points and per-slot stack | Separate process objects, independent images, parent/child lifecycle, resource tables, wait API, cancellation, SMP-safe synchronization |
| Syscalls | src/kernel.rs, architecture user assembly, README.md | yield, sleep, exit, ticks, bounded write | Versioned ABI, structured errors, safe copyin/copyout, process/thread/resource calls |
| Interrupts | src/kernel.rs, src/virt.rs, architecture files | IRQ vector, timer PPI, GICv2 ack/EOI | Generic registration/dispatch, shared IRQs, routing, GICv3, FIQ policy, SMP-safe handlers |
| Platform drivers | src/virt.rs | QEMU PL011 and GICv2 MMIO | HAL, driver lifecycle, phone SoC support, storage/display/input/USB/network/audio/modem/battery |
| Synchronization | src/kernel.rs | IRQ masking as single-CPU mutual exclusion | Spinlocks, wait queues, mutexes, memory-order rules, lock ordering and SMP safety |

## 6. Missing subsystems

Not present as functioning kernel subsystems in the audited main tree:
- General kernel heap and allocation-failure policy.
- General VM map/unmap/protect API.
- Dynamic process address-space creation and destruction.
- ELF or other executable loader; user programs are linked into the image.
- Filesystem/VFS and block storage.
- IPC, message queues and shared memory.
- Handles, capabilities, permission model and resource ownership.
- Driver manager and HAL beyond QEMU-specific code.
- Display, touch/input, USB, Wi-Fi, Bluetooth, modem, audio and battery drivers.
- SMP secondary-core bring-up, per-CPU state, multi-core scheduler and IRQ routing.
- Kernel stack guard pages, KASLR, ASIDs and documented speculative-execution mitigations.
- Versioned syscall ABI for Zig userspace.
- Physical-device validation and independent security review.

## 7. Broken, incompatible or high-risk constraints

1. GICv3 is deliberately unsupported: src/fdt.rs marks it V3Unsupported, src/kernel.rs accepts only V2, and src/virt.rs implements GICv2 register access.
2. Platform addresses are fixed: src/virt.rs fixes PL011 at 0x09000000 and RAM at 0x40000000; both MMU backends reject a different RAM base.
3. Memory discovery is not honored end-to-end: one contiguous region is assumed and the architecture map is capped at 1 GiB; reserved memory and holes are not modeled.
4. SMP is not implemented: scheduler/global state assumes one CPU. IRQ masking is explicitly used as mutual exclusion only under that assumption. The QEMU matrix's CPU count does not prove SMP; README says secondary cores are left off.
5. User spaces are constrained templates: common kernel/image mappings plus one per-slot stack and shared linked-in user text; no dynamic loader or general mapping API.
6. ARMv7 hardening is weaker: README notes the kernel is not blocked from executing user code; WXN is relied on to prevent writable+executable mappings.
7. FrameAlloc::reserve in src/frame.rs needs boundary and overflow tests; its arithmetic and void return contract are not sufficient for future multi-region memory ownership.
8. The FDT parser in src/fdt.rs checks many bounds but does not validate every full-spec header, block-overlap, version and token-depth constraint. Treat it as a restricted parser until hardened.
9. Interrupt dispatch in src/kernel.rs EOIs non-timer interrupts without dispatching to registered device handlers.
10. QEMU evidence is not physical hardware evidence; README and VERIFICATION.md explicitly limit claims to QEMU.

These findings are not silently fixed by K0.

## 8. Experimental and artifact classification

- migration/zig-dual-arch-foundation is a separate experimental branch. Its Zig entry/build code is not production kernel functionality.
- prebuilt/Image-aarch64 and prebuilt/zImage-armv7 are checksummed binary artifacts, not proof that the current source reproduces them.
- logs/* and VERIFICATION.md are historical, author-provided evidence. CI is stronger evidence for the exact commit/workflow only.
- No empty Rust module was identified. The syscall surface and QEMU driver are real but intentionally limited.

## 9. CI baseline

At audit time, GitHub Actions showed Host checks and ARM build and QEMU boot completed successfully on main commit 331434c73d64f2c6a4364dca4d439074b19d4ce8. The same workflows were queued on this assessment branch after branch creation. Final K0 status must be checked on the documentation commit. The separate Zig migration branch has failed Zig-kernel and Quality runs; those workflows are outside this Rust-only assessment and remain untouched.

## 10. K0 exit and later verification requirements

K0 is documentation-only. No implementation milestone is complete until implementation, tests, documentation and relevant CI evidence exist.

Required checks for later milestones:
- Host: cargo fmt --all -- --check; cargo test --locked --lib --tests; cargo clippy --locked --all-targets -- -D warnings.
- Cross-target: reproducible AArch64 and ARMv7-A compile/link, linker map/symbol/header validation, architecture-specific assembly validation.
- Emulation: boot must reach a unique success condition from the current kernel image. Compilation/linking is not boot success.
- Runtime: timer/interrupt, memory, scheduler, isolation, syscall and fault tests with CI logs retained.
- Hardware: separate device/SoC matrix; do not infer from QEMU.
- Safety: document unsafe invariants and regression-test changes to unsafe code.

## 11. K1 branch delta (in progress)

The K1 branch adds checked DTB handoff validation before raw-slice creation; bounded FDT header/block/token/property validation; multi-bank and reserved-region descriptions; allocator reservation of firmware and reserved-memory ranges; explicit boot/memory/per-CPU contract types; and regression tests. The current boot allocator still rejects multiple RAM banks because the architecture mapping and allocator are single-region. The parser now discovers GIC phandle and interrupt-cell metadata and validates parent associations for supported GICv2 IRQ tuples; full generic interrupt-domain routing remains incomplete. Architectural feature checks cover the current AArch64/ARMv7-A setup requirements, not a broad platform/SoC capability matrix. Final CI/QEMU evidence is pending.

## 12. Audit limitations

This review used GitHub source and workflow metadata. It did not perform a fresh local build, QEMU run, physical-hardware test, formal verification, cache-coherency validation or independent security review.


---

## 10. Updated implementation evidence — K2/K8 accelerated branch

**Verified base:** `main` at `16b91784d0c4b12752161edeb9e9d618c36f8d82`  
**Implementation branch:** `kernel/k2-k8-accelerated-completion`  
**Validated code commit:** `9837a21aefca475c1f9e25581c1375c2de6dedd8`

Since the historical K0/K1 assessment above, main contains K1 boot/FDT hardening, process/ELF/IPC/handle foundations, managed frame pool, VirtIO block I/O and Zig init integration. This branch further adds:

- A 2,048-entry static frame lease store with generational owner-bound leases, shared lease lifetime and process ELF page reclamation.
- AArch64 and ARMv7-A checked leaf mapping, walking, unmapping, permission updates and translation invalidation.
- Per-page user-buffer permission checks and bounded syscall copy-in/copy-out.
- GICv2 shared interrupt registration/enable/disable, monotonic time conversion, deadline queue and deferred-work queue.
- Scheduler blocked/wakeup state, priority updates and saturating accounting.
- QEMU sector-1 write/read-back validation on both architectures.

The latest code commit passed Host checks (`51146523440`), Quality (`51146523465`), ARM build/QEMU boot and acceptance matrix (`51146523442`), and Zig userspace U1 (`51146523448`).

The following gaps remain open: multi-bank boot mapping (the current boot path rejects multiple RAM banks), dynamic page-table allocation/reclamation, general address-space lifecycle, kernel heap, exception-fixup-safe user copies, GICv3, callback-driven deadline wakeups, complete wait queues/mutexes, full capability syscalls, generic driver lifecycle, network packet I/O, GPU/display, input delivery, driver/DMA isolation and full end-to-end stress/security qualification.

These results apply only to GitHub-hosted builds and the tested QEMU virt platform. They do not establish physical-device support or production readiness.
