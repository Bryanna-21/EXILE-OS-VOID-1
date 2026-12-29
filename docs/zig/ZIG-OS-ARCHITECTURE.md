# Nebula Mobile Zig OS Architecture

## Language and privilege boundary

Rust no_std remains the only privileged kernel. Zig implements userspace programs, ABI wrappers, runtime libraries, service orchestration, graphics, input, networking, storage and application foundations. Assembly is restricted to architecture entry, exception vectors, context switching and privilege transitions.

## Current verified kernel/user boundary

The AArch64 and ARMv7-A kernel supports:
- EL0/PL0 user-mode entry and validated ELF32/ELF64 loading.
- Fixed-capacity process scheduling, parent/child spawn/wait/reap and bounded IPC.
- Managed address spaces, page-backed process images/stacks and bounded user memory operations.
- Versioned ABI v1 for process, IPC, file, block, capability, input, Ethernet and GPU compositor operations.
- Process-owned capability grants; userspace does not receive raw MMIO addresses, queue descriptors or DMA mappings.
- QEMU VirtIO block/filesystem, network, GPU and input paths described in the K8 qualification documentation.

The Zig init ELF is built separately and embedded by the Rust kernel build. The kernel validates and loads it into user mode. The QEMU supervisor path launches short-lived child workers from validated embedded ELF images and checks IPC handshakes and wait/reap.

## Zig subsystem layout

- zig/user/abi.zig and syscall.zig: fixed ABI definitions and architecture syscall wrappers.
- zig/user/runtime.zig: bounded caller-provided arena and runtime helpers.
- zig/user/service_manager.zig and supervisor.zig: service lifecycle model and kernel-backed child-process orchestration.
- zig/storage, zig/network, zig/graphics and zig/input: bounded subsystem contracts and implementations.
- zig/apps: application foundations and registry models.

Many subsystem modules remain host-tested abstractions and are not all persistent independent service processes. The supervisor qualification workers are short-lived. This architecture is not a claim of a production desktop or handset OS.

## Architecture targets

AArch64 is primary and ARMv7-A is compatibility. No x86 OS target is part of this target matrix. SMP remains disabled and GICv3 is unsupported.
