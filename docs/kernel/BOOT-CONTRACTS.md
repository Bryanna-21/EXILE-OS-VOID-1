# Boot Contracts

## AArch64
- Image format: Linux arm64 Image header at the linker image address.
- Entry register: x0 contains the physical DTB address.
- Accepted entry exception levels: EL2 or EL1. Other levels are parked.
- EL2 path configures HCR for AArch64 EL1 execution, enables EL1 access to the physical counter/timer, initializes EL1 control state, and erets to EL1h with DAIF masked.
- EL1 path installs VBAR_EL1, initializes BSS and the boot stack, then calls `kmain(dtb)`.
- Rust boot contract assumes EL1. The existing early console remains before FDT-dependent platform setup.

## ARMv7-A
- Image format: Linux ARM zImage header.
- Entry register: r2 contains the physical DTB address.
- Accepted entry modes: HYP or SVC. Other modes are not treated as supported handoffs.
- HYP path configures the virtualization controls and generic timer access, then erets to SVC with asynchronous exceptions masked.
- SVC path initializes CPACR/FPEXC for the current userspace ABI, disables the MMU/cache state expected by the static setup, initializes BSS, stack and VBAR, then calls `kmain(dtb)`.
- Rust boot contract assumes SVC.

## DTB safety
The kernel validates the fixed-size FDT header address before reading totalsize. It then validates the complete DTB range with checked addition, 8-byte alignment, the supported RAM window and kernel-image exclusion before creating a byte slice. The parser independently validates FDT header blocks and all parser accesses.

## Compatibility policy
The existing QEMU Image/zImage entry paths are retained. No replacement boot protocol is claimed. Unsupported entry modes are not silently reinterpreted.
