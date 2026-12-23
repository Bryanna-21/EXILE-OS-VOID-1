#!/usr/bin/env bash
# Acceptance matrix in QEMU. Every case must reach SELFTEST: PASS with no [FAIL] line.
set -uo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")"
REPEAT="${REPEAT:-3}"
pass=0; fail=0
one() { # arch cpu mem smp machine-extra
  local q img log
  if [[ $1 == aarch64 ]]; then q=qemu-system-aarch64; img=dist/aarch64/Image; else q=qemu-system-arm; img=dist/armv7/zImage; fi
  log="$(mktemp)"
  timeout 90 "$q" -machine "virt,gic-version=2$5" -cpu "$2" -m "$3" -smp "$4" -display none \
    -monitor none -nic none -serial "file:$log" -kernel "$img" >/dev/null 2>&1
  local rc=$?
  local summary; summary="$(grep -a -- '-- done' "$log" | tr -d '\r')"
  if [[ $rc == 0 ]] && grep -aq "SELFTEST: PASS" "$log" && ! grep -aqE "\[FAIL\]|FATAL|PANIC" "$log"; then
    pass=$((pass+1)); printf 'PASS %-8s %-11s mem=%-5s smp=%s %-22s %s\n' "$1" "$2" "$3" "$4" "${5:-}" "$summary"
  else
    fail=$((fail+1)); printf 'FAIL %-8s %-11s mem=%-5s smp=%s %s rc=%s\n' "$1" "$2" "$3" "$4" "${5:-}" "$rc"; tail -100 "$log"
  fi
  rm -f "$log"
}
for r in $(seq "$REPEAT"); do
  echo "== round $r"
  for cpu in cortex-a53 cortex-a57 cortex-a72; do one aarch64 $cpu 256M 1 ""; done
  one aarch64 cortex-a53 64M 1 ""
  one aarch64 cortex-a53 65M 1 "" # partial 2-MiB block
  one aarch64 cortex-a53 1G 4 ""
  one aarch64 cortex-a53 2G 8 ""
  one aarch64 cortex-a53 256M 4 ",virtualization=on"
  for cpu in cortex-a7 cortex-a15; do one armv7 $cpu 256M 1 ""; done
  one armv7 cortex-a7 64M 1 ""
  one armv7 cortex-a7 65540K 1 "" # partial 1-MiB section
  one armv7 cortex-a7 1G 4 ""
  one armv7 cortex-a7 2G 4 ""
  one armv7 cortex-a15 256M 4 ",virtualization=on"
done
echo "matrix: $pass passed, $fail failed"
[[ $fail == 0 ]]
