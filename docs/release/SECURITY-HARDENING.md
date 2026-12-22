# Security Hardening

## Existing controls

- Rust `no_std` kernel remains authoritative.
- AArch64 and ARMv7-A MMU setup separates privileged and user access for current mappings.
- Each user process can map one private 4 KiB data page at a fixed virtual window; mappings are absent by default, isolated by per-slot backing pages, zeroed on map/unmap and TLB-invalidated. QEMU tests verify that access after unmapping faults only the offending child.
- Kernel text/rodata protection and W^X checks are exercised by QEMU self-tests.
- User-mode faults terminate the offending user task rather than the kernel.
- UART write validates user pointer ranges and caps writes.
- New IPC is fixed-capacity, validates source/destination user buffers and restricts communication to parent/child process relationships.
- ELF validation rejects malformed bounds, unsupported dynamic/TLS program headers, overlapping segments and writable-executable load segments.

## Remaining hardening

- ELF validation is not yet connected to a page-backed loader.
- Dynamic per-process mappings, ASIDs and address-space teardown are incomplete.
- No guard pages or kernel stack canaries.
- No capability/handle table or complete syscall argument policy.
- Process identifiers are kernel-managed, but a full process table and orphan/reparent semantics are absent.
- No service privilege separation or application permission enforcement.
- No fuzzing campaign or independent security review.

The current controls are not a security certification.
