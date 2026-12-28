#!/usr/bin/env bash
# Boot the Rust kernel on QEMU virt with FDT-described virtio block, network, GPU and input devices.
# The block path preserves unknown media; VirtIO network TX/RX is qualified with a QEMU DHCP exchange.
# Usage: ./run.sh aarch64|armv7 [extra qemu args...]
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")"
arch="${1:?usage: ./run.sh aarch64|armv7 [qemu args]}"; shift
case "$arch" in
  aarch64) q=(qemu-system-aarch64 -machine virt,gic-version=2 -cpu cortex-a53 -m 256M -kernel dist/aarch64/Image) ;;
  armv7)   q=(qemu-system-arm -machine virt,gic-version=2 -cpu cortex-a7 -m 256M -kernel dist/armv7/zImage) ;;
  *) echo "unknown arch $arch" >&2; exit 2 ;;
esac
log="$(mktemp)"
keep_disk=0
if [[ -n "${NEBULA_DISK_IMAGE:-}" ]]; then
  disk="$NEBULA_DISK_IMAGE"
  mkdir -p "$(dirname "$disk")"
  keep_disk=1
else
  disk="$(mktemp)"
  rm -f "$disk"
fi
log_name="${QEMU_LOG_NAME:-qemu.log}"
nebula_test="${NEBULA_FS_TEST:-0}"
fat32_test="${FAT32_FS_TEST:-0}"
if [[ "$nebula_test" == "1" && "$fat32_test" == "1" ]]; then
  echo "choose only one filesystem test image" >&2
  exit 2
fi
if [[ "$fat32_test" == "1" ]]; then
  if [[ ! -e "$disk" ]]; then
    truncate -s 34089472 "$disk"
    python3 scripts/mk-fat32-image.py "$disk"
  elif [[ "$(stat -c %s "$disk")" != "34089472" ]]; then
    echo "existing FAT32 test image has an unexpected size: $disk" >&2
    exit 2
  fi
else
  if [[ ! -e "$disk" ]]; then
    truncate -s 16M "$disk"
    if [[ "$nebula_test" == "1" ]]; then
      python3 scripts/mk-nebula-fs-image.py "$disk"
    fi
  elif [[ "$nebula_test" == "1" && "$(stat -c %s "$disk")" != "16777216" ]]; then
    echo "existing NebulaFS test image has an unexpected size: $disk" >&2
    exit 2
  fi
fi
cleanup() {
  rm -f "$log"
  if [[ "$keep_disk" == "0" ]]; then rm -f "$disk"; fi
}
trap cleanup EXIT
if ! timeout 90 "${q[@]}" -display none -monitor none \
  -drive "if=none,format=raw,file=$disk,id=vd0" \
  -device virtio-blk-device,drive=vd0,bus=virtio-mmio-bus.0 \
  -netdev user,id=net0 \
  -device virtio-net-device,netdev=net0,bus=virtio-mmio-bus.1 \
  -device virtio-gpu-device,bus=virtio-mmio-bus.2 \
  -device virtio-keyboard-device,bus=virtio-mmio-bus.3 \
  -device virtio-mouse-device,bus=virtio-mmio-bus.4 \
  -serial "file:$log" "$@"; then
  mkdir -p "dist/$arch"
  cp "$log" "dist/$arch/qemu-failure.log"
  cat "$log"
  echo "QEMU failed or timed out" >&2
  exit 1
fi
mkdir -p "dist/$arch"
cp "$log" "dist/$arch/$log_name"
cat "$log"
grep -q "NEBULA-MOBILE SELFTEST: PASS" "$log"
grep -q "virtio-mmio: Block" "$log"
grep -q "virtio-mmio: Network" "$log"
grep -q "virtio-mmio: Gpu" "$log"
grep -q "virtio-mmio: Input" "$log"
grep -q "virtio-net: DHCP discover/offer PASS" "$log"
grep -q "NEBULA-INIT: network config PASS" "$log"
grep -q "virtio-gpu: 2D presentation PASS" "$log"
if [[ "${NEBULA_FS_TEST:-0}" == "1" || "${FAT32_FS_TEST:-0}" == "1" ]]; then
  grep -q "nebula-fs: existing volume mounted" "$log"
else
  grep -q "nebula-fs: volume not mounted; media left unchanged" "$log"
fi
if [[ -f "dist/$arch/zig-init-embedded" ]]; then
  grep -q "NEBULA-INIT: Zig userspace entered" "$log"
  grep -q "NEBULA-INIT: validated block read" "$log"
  if [[ "${NEBULA_FS_TEST:-0}" == "1" || "${FAT32_FS_TEST:-0}" == "1" ]]; then
    grep -q "NEBULA-INIT: file syscalls PASS" "$log"
    if [[ "${PERSISTENCE_TEST:-0}" == "1" ]]; then
      grep -q "NEBULA-INIT: file persistence PASS" "$log"
    fi
  fi
fi
