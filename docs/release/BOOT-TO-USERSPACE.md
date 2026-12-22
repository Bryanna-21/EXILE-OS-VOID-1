# Boot to Userspace

**Status: kernel boot and self-test only; production Zig init launch is not yet implemented.**

## Current boot path

1. QEMU `virt` or compatible boot firmware enters the architecture-specific Rust boot stub.
2. The stub establishes the initial exception level, stack and vector table.
3. Rust `kmain` initializes PL011 serial, parses the supplied FDT, configures the MMU, frame allocator, GICv2 and timer.
4. The kernel starts its supervisor thread.
5. The supervisor runs kernel, scheduler, memory-protection and statically linked user-mode self-tests.
6. The current test supervisor powers off the QEMU machine after reporting PASS/FAIL.

## Not yet connected

- No boot-time ELF file is supplied to the kernel.
- The ELF validator does not copy or map load segments.
- Zig `_start` is built as a separate ELF artifact but is not loaded by Rust.
- No production init process is created from that ELF.
- No root filesystem is mounted.
- No display/input or network service startup is performed.
- No production service manager or system UI is launched.

## Required completion evidence

A future release candidate must show the exact kernel commit, init ELF hash, loader result, process ID, init serial output, service readiness, filesystem read/write test, device tests and orderly shutdown in a single hosted QEMU run for each supported architecture.
