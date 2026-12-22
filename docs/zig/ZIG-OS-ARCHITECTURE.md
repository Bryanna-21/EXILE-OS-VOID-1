# Nebula Mobile Zig OS Architecture

## Language and privilege boundary

The Rust `no_std` implementation remains the only privileged kernel. Zig is
used for userspace programs and, in later milestones, userspace services,
runtime libraries, applications, and supporting OS infrastructure. Assembly
is limited to the architecture-specific SVC instruction emitted by the syscall
wrapper.

## Current verified kernel/user boundary

The merged Rust kernel currently provides a small, fixed user-task environment:

- AArch64 EL0 and ARMv7-A User mode entry frames.
- Eight scheduler slots including the idle slot (therefore at most seven
  non-idle tasks in the current scheduler).
- Per-slot user stack mappings and a shared user-text region embedded in the
  kernel image.
- SVC calls for yield, sleep, exit, ticks, and bounded UART write.
- The write syscall accepts at most 128 bytes and validates the supplied
  address against the current task's user-text or user-stack ranges.

The kernel does **not** currently expose a general ELF loader, process-create
syscall, dynamic address-space API, userspace heap syscall, file descriptors,
filesystem, IPC, capabilities, device enumeration service, graphics API, or
networking API. The Zig implementation must not pretend these facilities exist.

## U1 layout

- `zig/user/abi.zig`: syscall numbers, error sentinel, and ABI tests.
- `zig/user/syscall.zig`: AArch64 and ARMv7-A SVC wrappers.
- `zig/user/runtime.zig`: bounded caller-provided arena and runtime helpers.
- `zig/user/main.zig`: minimal freestanding ELF entry point.
- `zig/user/tests.zig`: host-run ABI/runtime tests.

The arena only manages memory supplied by a future loader. It does not request
memory from the kernel. The executable is a build/link validation artifact,
not yet a runnable application: the kernel has no ELF loader or syscall to
create a user process.

## Architecture targets

AArch64 is the primary target and uses the AAPCS64 syscall register convention
already implemented by the kernel. ARMv7-A compatibility uses the ARM EABI
register convention already implemented by the kernel. No x86 userspace target
is part of this OS target matrix.
