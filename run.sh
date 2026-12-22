#!/usr/bin/env bash
# Boot in QEMU and fail unless the kernel self-test reports PASS.
# Usage: ./run.sh aarch64|armv7 [extra qemu args...]
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")"
arch="${1:?usage: ./run.sh aarch64|armv7 [qemu args]}"; shift
case "$arch" in
  aarch64) q=(qemu-system-aarch64 -machine virt,gic-version=2 -cpu cortex-a53 -m 256M -kernel dist/aarch64/Image) ;;
  armv7)   q=(qemu-system-arm -machine virt,gic-version=2 -cpu cortex-a7 -m 256M -kernel dist/armv7/zImage) ;;
  *) echo "unknown arch $arch" >&2; exit 2 ;;
esac
log="$(mktemp)"; trap 'rm -f "$log"' EXIT
timeout 90 "${q[@]}" -display none -monitor none -nic none -serial "file:$log" "$@" || { cat "$log"; echo "QEMU failed or timed out" >&2; exit 1; }
cat "$log"
grep -q "NEBULA-MOBILE SELFTEST: PASS" "$log"
