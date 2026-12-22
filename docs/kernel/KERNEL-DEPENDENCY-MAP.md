# Nebula Mobile Rust Kernel — Dependency Map

K1 merged into main at 3e3fee4afc1bec829e1533000262e707b066a244. K2–K8 work is on kernel/k2-k8-complete-kernel-foundation.
This map describes current code dependencies and the intended future layering. It is not evidence that every future subsystem exists.

## 1. Current source dependency graph

    Cargo/build/linker
          |
       src/main.rs
          |
      +---+---+
      |       |
    arch/a64 arch/a32
      |       |
      +-- trap ABI --+
                     |
                 kernel.rs
       +-------------+-------------+
       |             |             |
      fdt           frame         sched
       |             |             |
       +-------------+-------------+
                     |
                   virt
                     |
                 selftest

Host-testable library:
src/lib.rs exports boot, elf, fdt, frame, frame_pool, fs, handles, ipc, process, pt, pt32, sched and uaccess.
tests/host.rs tests those modules and checked-in DTB fixtures.

## 2. Existing module responsibilities

| Module | Responsibility | Dependencies and constraints |
|---|---|---|
| src/fdt.rs | Bounded FDT parser | Header/block/token/property validation; bounded multi-bank and reservation-map representation; GICv2/V3Unsupported |
| src/frame.rs | Legacy bitmap frame allocator | Caller supplies a contiguous span; retained for compatibility |
| src/frame_pool.rs | Managed frame pool | Tracks usable-page membership and boot reservations; discontiguous ranges supported by host-tested pool, while current boot MMU remains single-bank |
| src/pt.rs | AArch64 descriptor encoding | No dynamic table allocator or walker |
| src/pt32.rs | ARMv7 short-descriptor encoding | Uses shared page-kind policy |
| src/sched.rs | Fixed-slot scheduler state machine | No SMP, locks or process objects |
| src/uaccess.rs | Bounded user-range predicate | Not fault-safe copyin/copyout |
| src/arch/a64.rs | AArch64 trap, timer, PSCI and MMU | Coupled to kernel, virt, descriptor/FDT/scheduler APIs; static mapping templates |
| src/arch/a32.rs | ARMv7 trap, timer, PSCI and MMU | Same high-level coupling; static mapping templates |
| src/arch/*_boot.S | Entry, mode transition, vectors, context frame | Linker symbols and Rust kmain/trap ABI; frame layout must match exactly |
| src/arch/*_user.S | Linked-in user test payloads | Current syscall ABI; not an app runtime |
| src/virt.rs | QEMU PL011 and GICv2 | Fixed MMIO addresses and timer interrupt ID |
| src/kernel.rs | Boot, globals, thread lifecycle, trap/syscall policy | Single-CPU global mutable state and IRQ-mask locking |
| src/selftest.rs | On-boot runtime tests | Kernel and architecture interfaces |
| tests/host.rs | Host regression tests | Core library and DTB fixtures |
| build.rs/scripts/workflows | Build, link and boot automation | Rust targets, LLVM objcopy and QEMU |

## 3. Intended future layering

    Zig userspace and services
              |
       Versioned syscall ABI
              |
    Kernel interfaces: syscalls, handles, permissions
              |
    Process/thread/IPC services
              |
    Virtual + physical memory
              |
    Architecture HAL: CPU, MMU, traps, timer, IRQ
              |
    Platform discovery + driver model
              |
    SoC/QEMU device drivers
              |
       ARM64 / ARMv7 hardware

Cross-cutting dependencies:
- Synchronization is required before SMP, concurrent IRQ handlers or shared driver queues.
- FDT/platform discovery feeds memory ownership, interrupt-controller selection and driver matching.
- Fault-safe user access depends on address-space metadata and page-fault handling.
- Process lifecycle depends on VM teardown, thread cleanup and resource ownership.
- Driver registration depends on interrupt abstraction, MMIO mapping and synchronization.
- Zig integration depends on a stable syscall ABI, not Rust internal layouts.

## 4. Milestone dependency order

| Milestone | Prerequisites | Unlocks |
|---|---|---|
| K0 assessment | Existing baseline | Factual inventory and plan |
| K1 boot/architecture | K0 | DTB handoff validation, bounded platform memory description, CPU setup and per-CPU groundwork; multi-bank allocator support remains K2 |
| K2 memory | K1 | Frame ownership, dynamic VM, heap and address spaces |
| K3 interrupts/timers | K1 plus synchronization groundwork | GICv2/v3, interrupt dispatch and timer service |
| K4 multitasking | K2 + K3 + synchronization | Process/thread lifecycle and optional SMP |
| K5 interfaces | K2 + K4 | Stable syscall ABI, safe user copy, handles and permissions |
| K6 drivers | K1 + K2 + K3 | Driver model and device services |
| K7 security | K2 + K4 + K5 + K6 | Enforced isolation and resource policy |
| K8 integration | K1–K7 | Zig userspace integration and reliability evidence |

K2 and K3 can proceed in parallel after K1. K4 must not enable SMP before memory, interrupt and synchronization prerequisites pass. K5 should stabilize only after process and memory contracts exist.

## 5. Zig ABI boundary

Zig userspace must depend only on documented, versioned contracts:
- ABI version, syscall numbers and register conventions per architecture.
- Fixed-width integer types and explicit error encoding.
- Process/thread lifecycle semantics.
- Memory mapping and protection semantics.
- Handle ownership and permission rules.
- User buffer validation and lifetime rules.

Do not expose Rust enums, usize, compiler layout, internal scheduler IDs or raw kernel pointers as stable ABI. Use fixed-width ABI structures with explicit size/version fields. Document AArch64 and ARMv7 calling conventions separately where they differ.

## 6. Critical invariants

1. Exception assembly frame layout must exactly match each architecture's Rust Frame.
2. No physical page may be freed while any page table, stack, image, DTB or device mapping references it.
3. No user mapping may be writable and executable simultaneously.
4. User pointers must be checked against the current process mapping; copies must be fault-safe.
5. IRQ handlers must not acquire locks held by interrupted code unless the protocol prevents deadlock.
6. IRQ masking is not an SMP lock; replace single-core assumptions before enabling secondary CPUs.
7. GIC selection must follow discovered hardware data and be validated before enabling interrupts.
8. Heap and page-table allocation need explicit failure and rollback semantics.
9. Zig ABI changes must be versioned and tested against an independently built userspace caller.
