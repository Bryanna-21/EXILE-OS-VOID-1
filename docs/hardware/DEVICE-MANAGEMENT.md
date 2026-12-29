# U4 — Device management

The Zig device registry defines typed descriptors, bounded registration/enumeration, MMIO/IRQ conflict checks and explicit lifecycle transitions. The Zig service registry models device-bound services and dependency-ordered startup. These are userspace metadata/policy abstractions; they do not directly probe or dereference hardware.

The Rust kernel validates the boot DTB, discovers supported platform resources and binds the QEMU VirtIO block, network, GPU and input devices through kernel-owned drivers and a bounded driver registry. Device operations exposed to Zig init use capability-checked ABI v1 syscalls. Raw MMIO, queue descriptors and DMA addresses remain kernel-owned.

The Zig registry is not a generic driver loader. Arbitrary userspace MMIO mapping, interrupt subscription, general device-control syscalls, IOMMU-backed isolation and physical-device initialization are not implemented.
