# Provenance

Nebula Mobile is developed for EXILE-OS-VOID-1 and is licensed under Apache-2.0.

The initial AArch64 entry stub was informed by the small entry stub in EXILE-OS
(`Nebula-Kernel/Source/EUK/src/arch/aarch64/`, Apache-2.0): the EL2-to-EL1
transition and PL011 console follow that design. The rest of the kernel and
userspace implementation was written independently.

This repository does not import or port EUK/OMNI subsystem implementations.
That is a statement about code provenance, not feature absence: capabilities,
IPC, process services, storage, networking and device policy in Nebula Mobile
are independently implemented in this repository.
