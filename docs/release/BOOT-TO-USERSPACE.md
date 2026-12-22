# Boot to Userspace

**Verified target path: Rust kernel boot → validated Zig init ELF → real user-mode execution → kernel-mediated VirtIO block read → process exit and wait.** This does not yet start a persistent desktop system.

## Startup path

1. QEMU virt enters the architecture assembly boot stub.
2. Rust kernel initialization configures serial, parses FDT, enables the MMU, initializes frame allocation, GICv2 and the generic timer.
3. The build compiles `zig/user/main.zig` as a freestanding ELF for the target architecture. The kernel build embeds the exact ELF bytes.
4. The kernel validates ELF32/ELF64 headers and PT_LOAD segments, rejects W^X and overlapping page layouts, allocates private frames, copies file-backed data, zeroes BSS, and maps each page with its segment permissions.
5. The scheduler starts the process in EL0 (AArch64) or PL0 (ARMv7-A).
6. Zig init invokes syscall ABI v1 to write its entry marker.
7. Zig init invokes syscall 13 to read sector 0 from the initialized VirtIO block device. The kernel checks the complete 512-byte destination against writable user mappings, reads into a kernel-owned buffer, then copies to userspace.
8. Zig init validates the QEMU test marker and exits. The kernel supervisor waits for the process and verifies its exit result.

## QEMU evidence requirements

The boot workflow requires:
- `NEBULA-MOBILE SELFTEST: PASS`
- `NEBULA-INIT: Zig userspace entered`
- `NEBULA-INIT: validated block read`
- `virtio-blk: sector 0 read OK`

The first line covers the kernel self-tests; the init markers prove the Zig executable ran and completed a block read through the user/kernel boundary.

## Not yet integrated

- Persistent service manager and real independent service processes.
- Mounted root filesystem and user-facing file APIs.
- VirtIO network packet path.
- VirtIO GPU framebuffer/display presentation.
- Keyboard/mouse event delivery.
- System UI and packaged application launch.

Do not describe these components as running until their drivers, kernel interfaces, runtime integration and end-to-end tests exist.
