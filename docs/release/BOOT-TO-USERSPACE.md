# Boot to Userspace

**Verified target path:** Rust kernel boot → validated Zig init ELF → real user-mode execution → process operations and IPC → capability-checked device/file operations on QEMU AArch64 and ARMv7-A.

This is an integrated experimental system, not yet a persistent production desktop or handset environment.

## Startup and qualification path

1. QEMU virt enters the architecture assembly boot stub.
2. Rust kernel initialization configures serial, parses FDT, enables the MMU, initializes managed memory, GICv2 and the generic timer.
3. The build compiles zig/user/main.zig as a freestanding ELF for the target architecture. The kernel build embeds the exact ELF bytes.
4. The kernel validates ELF32/ELF64 headers and PT_LOAD segments, rejects W^X and invalid layouts, allocates private frames and maps each page with segment permissions.
5. The scheduler starts the process in EL0 (AArch64) or PL0 (ARMv7-A).
6. Zig init exercises ABI v1 process, IPC, file and device operations.
7. The QEMU qualification checks mounted NebulaFS v1/FAT32 persistence, DHCP and bounded packet I/O, GPU compositor presentation, keyboard event delivery and the supervised child lifecycle path.
8. The kernel supervisor waits for process completion and verifies exit results.

## QEMU evidence

The workflows require kernel self-test and userspace markers for the relevant qualification paths, including file persistence, network packet TX/RX, GPU presentation, input event delivery and supervised services. The ARM/QEMU workflow also runs the configured acceptance matrix. Use the current PR head's run logs for exact evidence.

## Remaining integration gates

- Persistent production service daemons, manifests and sustained crash/restart policy.
- Storage flush barriers and crash/power-loss consistency.
- General TCP networking, DHCP renewal, Wi-Fi and concurrent socket delivery.
- Complete input stack, interrupt-driven input, gesture processing and physical touch/keyboard drivers.
- Persistent window-management service, accelerated rendering, multiple displays and physical display support.
- Broader adversarial stress, fuzzing, independent security review, performance baselines and physical-device qualification.

Do not describe host-tested models or QEMU-only paths as physical hardware support.
