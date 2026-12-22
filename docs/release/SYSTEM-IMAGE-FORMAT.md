# System Image Format

**NBI v1 is implemented for deterministic packaging and structural/hash validation. It is a release bundle, not yet a directly bootable disk or mounted root filesystem.**

## Container layout

All integer fields are little-endian. The file begins with a fixed 16-byte header:

| Offset | Size | Field |
|---:|---:|---|
| 0 | 8 | ASCII magic `NEBULAN1` |
| 8 | 4 | Format version (`1`) |
| 12 | 4 | UTF-8 manifest byte length |

The header is followed by canonical UTF-8 JSON (sorted keys, compact separators), then the component payloads in manifest order. Each component entry contains:

- `name`: unique component identifier.
- `media_type`: descriptive payload type.
- `offset`: absolute byte offset from the start of the NBI file.
- `size`: exact payload size in bytes.
- `sha256`: lowercase SHA-256 digest of the payload.

The verifier rejects unsupported magic/version, malformed or truncated manifests, duplicate or missing components, overlapping/out-of-range component ranges, digest mismatches, and trailing bytes.

## Required components

- `kernel-elf`: linked Rust kernel ELF.
- `kernel-image`: raw architecture-specific boot payload (`Image` or `zImage`).
- `init-elf`: freestanding Zig init ELF for the same architecture.
- `initramfs-seed`: deterministic USTAR archive containing `/bin/init`, service bootstrap metadata, and an empty application index.

The manifest records the architecture, QEMU virt target, init ABI version, and whether the initramfs is supported by the runtime.

## Build and verify

Hosted ARM/QEMU CI builds separate AArch64 and ARMv7-A bundles after building the corresponding Rust kernel and Zig init ELF:

```sh
python3 scripts/mk-system-image.py build --arch aarch64 \
  --kernel-elf dist/aarch64/nebula-mobile.elf \
  --kernel-image dist/aarch64/Image \
  --init-elf dist/aarch64/nebula-init.elf \
  --output dist/aarch64/nebula-mobile.nbi
python3 scripts/mk-system-image.py verify --image dist/aarch64/nebula-mobile.nbi
```

The archive metadata uses fixed ownership, modes and timestamps; JSON serialization and component order are deterministic. The verifier recomputes every payload hash.

## Runtime limitation

The current kernel does **not** parse NBI files or mount the bundled USTAR initramfs. The image is a reproducible, integrity-checked delivery container for the kernel/init pair and a rootfs seed. It must not be described as a complete installed system image until boot-time component loading and a real filesystem mount/read/write path are implemented and tested.
