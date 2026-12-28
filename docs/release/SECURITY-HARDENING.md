# Security Hardening

## Implemented controls

- Rust remains the authoritative kernel; Zig runs at user privilege.
- AArch64 and ARMv7-A page-table policies separate kernel and user mappings and enforce W^X.
- ELF loader validates architecture, file and memory ranges, alignment, entry point, segment overlap and writable-executable segments before mapping.
- ELF image pages are allocated per process, populated by the kernel, and reclaimed on process exit.
- User faults terminate the offending task and are contained by the supervisor.
- User pointer checks reject overflow and ranges outside the calling process's readable or writable mappings.
- IPC is bounded and limited to parent/child process relationships.
- Syscall 13 validates a complete 512-byte writable userspace destination and copies data from a kernel-owned sector buffer; userspace never receives the driver's DMA buffer address.
- VirtIO block requests are serialized on the current single-core polling driver.

## Remaining security work

- General dynamic virtual-memory mappings and address-space teardown.
- Capability/handle table and application permission enforcement.
- Persistent service privilege separation and process supervision.
- Block writes and asynchronous/concurrent DMA ownership.
- Guard pages, stack canaries, broad fuzzing, fault-injection campaigns and independent review.

These controls are an engineering baseline, not a security certification.


## K7 capability and driver policy additions

The current K7 consolidation branch adds owner-scoped capability enumeration,
inspection, close/revocation, and rights-attenuating transfer restricted to
live direct parent/child processes. It also adds a process-bound software
driver sandbox policy for active-device MMIO/IRQ claims and DMA descriptor
range/direction checks.

These additions are software authorization boundaries only. The QEMU virt
baseline does not provide the configured IOMMU path required for
hardware-enforced DMA isolation, and the software sandbox is not yet a complete
user-mode driver execution runtime. Neither is represented as hardware
isolation or security certification.
