#!/usr/bin/env python3
"""Fail if Zig syscall constants drift from the implemented Rust kernel ABI."""
from pathlib import Path
import re
import sys

kernel = Path("src/kernel.rs").read_text(encoding="utf-8")
zig_abi = Path("zig/user/abi.zig").read_text(encoding="utf-8")
pairs = {
    "SYS_YIELD": 1,
    "SYS_SLEEP": 2,
    "SYS_EXIT": 3,
    "SYS_TICKS": 4,
    "SYS_WRITE": 5,
    "SYS_SPAWN": 6,
    "SYS_WAIT": 7,
    "SYS_SEND": 8,
    "SYS_RECV": 9,
    "SYS_GETPID": 10,
    "SYS_MMAP": 11,
    "SYS_MUNMAP": 12,
    "SYS_BLOCK_READ_SECTOR": 13,
    "SYS_FILE_OPEN": 16,
    "SYS_FILE_READ": 17,
    "SYS_FILE_WRITE": 18,
    "SYS_FILE_SEEK": 19,
    "SYS_FILE_CLOSE": 20,
    "SYS_FILE_READ_DIR": 21,
    "SYS_ABI_VERSION": 0,
}
for name, expected in pairs.items():
    rust_match = re.search(rf"pub const {name}: u64 = (\d+);", kernel)
    zig_match = re.search(rf"pub const {name}: u64 = (\d+);", zig_abi)
    if not rust_match or not zig_match:
        print(f"missing ABI constant: {name}", file=sys.stderr)
        raise SystemExit(1)
    rust_value = int(rust_match.group(1))
    zig_value = int(zig_match.group(1))
    if rust_value != expected or zig_value != expected:
        print(f"{name}: Rust={rust_value}, Zig={zig_value}, expected={expected}", file=sys.stderr)
        raise SystemExit(1)

if "pub const ABI_VERSION: u64 = 1;" not in kernel or "pub const version: u32 = 1;" not in zig_abi:
    print("Rust/Zig syscall ABI version mismatch", file=sys.stderr)
    raise SystemExit(1)

if "pub const ERR: u64 = u64::MAX;" not in kernel:
    print("Rust error sentinel changed; update Zig ABI check", file=sys.stderr)
    raise SystemExit(1)
if "pub const ERR: u64 = 0xffff_ffff_ffff_ffff;" not in zig_abi:
    print("Zig error sentinel changed", file=sys.stderr)
    raise SystemExit(1)
print("Rust/Zig syscall ABI constants match.")
