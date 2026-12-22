# Zig migration: dual-architecture foundation

## Decision

Nebula Mobile is moving toward a shared Zig kernel with AArch64 and x86_64 as
first-class targets. ARMv7-A remains in the existing Rust baseline while its
long-term status is evaluated.

## Preservation rule

The Rust implementation, its scripts, tests, historical logs, and prebuilt
images remain unchanged during this foundation stage. Zig is additive. No
existing Rust boot path is removed or represented as migrated.

## Current Zig foundation

- Zig 0.13.0 is pinned for reproducible CI.
- `zig build -Darch=aarch64` compiles a freestanding AArch64 ELF.
- `zig build -Darch=x86_64` compiles a freestanding x86_64 ELF.
- `zig build test` runs host-side Zig tests.
- The current entry point is only a compile/link bring-up point. It does not
  initialize a platform, emit serial markers, or satisfy a QEMU boot test.

## Next implementation gates

1. Select and implement explicit boot contracts for AArch64 and x86_64.
2. Add architecture startup, linker layouts, serial drivers, and observable
   boot markers; then add genuine QEMU boot tests.
3. Implement memory and interrupt foundations before adding scheduler/services.
4. Build libc, init, shell, and applications only after stable kernel/user ABI
   contracts exist.
5. Add root filesystem and ISO/disk image generation only after userland exists.

The image, userland, and release pipelines must not publish placeholder
artifacts or report successful boot tests against a kernel that cannot boot.
