# Boot to Userspace

**Status: Rust kernel boot and embedded Zig init execution are implemented on the R1–R5 branch. The complete service/filesystem/device/UI startup chain is not yet implemented.**

## Current boot path

1. QEMU `virt` or compatible boot firmware enters the architecture-specific Rust boot stub.
2. The stub establishes the initial exception level, stack and vector table.
3. Rust `kmain` initializes PL011 serial, parses the supplied FDT, configures the MMU, frame allocator, GICv2 and generic timer.
4. The build script compiles the Zig init ELF for the selected architecture and supplies it to the Rust build as `NEBULA_INIT_ELF_PATH`; the linked kernel embeds those bytes.
5. The kernel starts its supervisor thread and runs the kernel, scheduler, memory-protection and process self-tests.
6. The supervisor calls `spawn_embedded_init`. Rust validates the ELF architecture and load plan, allocates private frames for each PT_LOAD page, copies file-backed bytes, zeroes the remaining memory (including BSS), maps the pages into the process page tables with segment permissions, and schedules the process in EL0/PL0.
7. Zig `_start` writes `NEBULA-INIT: Zig userspace entered` through the real syscall ABI and exits. The supervisor waits for and checks its process result.
8. The self-test supervisor reports PASS/FAIL and powers off the QEMU test machine.

## What this proves

A successful hosted QEMU run that includes the init marker proves the architecture-matched Zig ELF was embedded, validated, mapped and executed as a user process by the Rust kernel. It is distinct from merely compiling the ELF or printing a simulated startup trace.

## Not yet connected

- The Zig init currently logs and exits; it does not run a persistent production service manager.
- The Zig service manager module is a tested lifecycle/dependency model, not yet a kernel-backed process launcher or watchdog.
- The NBI initramfs seed is packaged but the kernel does not yet mount it; there is no production filesystem read/write path.
- VirtIO network, GPU and input transports are discovered, but packet I/O, display rendering and input-event delivery are not implemented.
- No system UI or application session is launched.

## Required next evidence

A release candidate still needs a persistent init/service startup, real filesystem mount and read/write test, operational display/input/network paths, orderly service shutdown/recovery, and a boot test that proves those functions on each supported architecture.
