# K12 — Extended soak and release-artifact qualification

## Scope

This increment extends the existing scheduled/manual QEMU soak rather than replacing it. The soak retains its repeated 15-profile ARM32/ARM64 matrix and resident-service rounds, then packages both architecture outputs as NBI bundles and creates a verified release inventory.

A separate manual/tag-triggered workflow builds both architectures, builds each NBI bundle twice from identical inputs and compares the bytes, runs inventory regression tests, and uploads the verified outputs with a 90-day retention period.

## Artifact inventory

`scripts/qualify-release-artifacts.py` records the full source commit, release label, QEMU virt target, architecture set, and SHA-256 digest of every file under `dist/`. It writes:

- `dist/release/manifest.json`: canonical, reviewable artifact inventory and build identity.
- `dist/release/SHA256SUMS`: conventional checksum list for all inventoried artifacts.

Verification rejects missing required ARM components, unsafe paths, symlinks, missing or modified files, unlisted extra files, and checksum-list drift. Required components include each architecture's raw boot image, kernel ELF, Zig init ELF and NBI bundle.

## Reproducibility boundary

NBI packaging is already designed to be deterministic. The release workflow now independently rebuilds each bundle from the same component inputs and uses a byte-for-byte comparison. This proves packaging reproducibility for those inputs; it does not prove that the upstream Rust/Zig toolchains produce bit-identical binaries across different runners or toolchain environments.

## Qualification boundary

The QEMU soak and artifact workflow qualify the documented QEMU virt target only. Uploaded bundles remain delivery containers: the NBI format documentation explicitly states that the kernel does not yet mount the bundled initramfs seed. These workflows do not establish a bootable installed root filesystem, physical-device compatibility, filesystem crash consistency, or production signing-key readiness.

A scheduled workflow definition is not evidence that its scheduled run completed. Claims require successful, current-run logs and artifacts.
