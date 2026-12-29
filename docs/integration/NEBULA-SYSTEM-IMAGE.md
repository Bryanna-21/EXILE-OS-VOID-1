# U10 — Nebula System Image Status

NBI v1 deterministic packaging and structural/SHA-256 validation are implemented. The bundle contains the Rust kernel ELF, architecture-specific raw boot payload, Zig init ELF and a deterministic USTAR initramfs seed. The packaging tool checks that kernel and init ELFs match the requested architecture.

The NBI bundle is a release container, not a directly bootable disk or mounted root filesystem. The current kernel embeds and executes the Zig init ELF through its established boot path and mounts supported NebulaFS v1 or FAT32 volumes from the configured VirtIO block device. It does not yet parse NBI files at boot or mount the bundled USTAR initramfs seed.

A production system image still requires boot-time NBI component loading, runtime initramfs/rootfs mounting, persistent production services and packaged application installation. QEMU kernel/init execution and NBI structural validation are separate claims.
