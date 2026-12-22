# System Image Format

**Status: complete system-image format not yet implemented.**

## Existing artifacts

The current `build.sh` creates:
- `dist/aarch64/nebula-mobile.elf` and raw `Image`.
- `dist/armv7/nebula-mobile.elf` and raw `zImage`.

These are kernel-only boot artifacts. They do not contain a root filesystem, Zig init executable, service configuration, application packages or device firmware.

## Required future container

The eventual system image must use a documented, versioned manifest and independently verifiable component hashes. It must describe:
- Architecture and boot protocol.
- Kernel ELF and bootable kernel payload.
- Root filesystem image and filesystem type.
- Init ELF and its ABI version.
- Service configuration and application package index.
- Device/board compatibility requirements.
- Build provenance and SHA-256 checksums.

No image magic, offsets, compression scheme or partition layout is declared until an implementation and parser/validator are committed together.
