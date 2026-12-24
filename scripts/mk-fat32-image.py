#!/usr/bin/env python3
"""Create a deterministic FAT32 superfloppy image for the QEMU filesystem test."""
from pathlib import Path
import struct
import sys

SECTOR = 512
RESERVED = 32
FAT_COPIES = 2
FAT_SECTORS = 512
CLUSTERS = 65_525
DATA_START = RESERVED + FAT_COPIES * FAT_SECTORS
TOTAL_SECTORS = DATA_START + CLUSTERS
IMAGE_BYTES = TOTAL_SECTORS * SECTOR

if len(sys.argv) != 2:
    raise SystemExit(f"usage: {sys.argv[0]} IMAGE")

image = Path(sys.argv[1])
if not image.exists() or image.stat().st_size != IMAGE_BYTES:
    raise SystemExit(f"image must already be a {IMAGE_BYTES}-byte file")

boot = bytearray(SECTOR)
boot[0:3] = b"\xeb\x58\x90"
boot[3:11] = b"NEBULAFS "
struct.pack_into("<H", boot, 11, SECTOR)
boot[13] = 1
struct.pack_into("<H", boot, 14, RESERVED)
boot[16] = FAT_COPIES
struct.pack_into("<H", boot, 17, 0)
struct.pack_into("<H", boot, 19, 0)
boot[21] = 0xF8
struct.pack_into("<H", boot, 22, 0)
struct.pack_into("<H", boot, 24, 63)
struct.pack_into("<H", boot, 26, 255)
struct.pack_into("<I", boot, 28, 0)
struct.pack_into("<I", boot, 32, TOTAL_SECTORS)
struct.pack_into("<I", boot, 36, FAT_SECTORS)
struct.pack_into("<H", boot, 40, 0)
struct.pack_into("<H", boot, 42, 0)
struct.pack_into("<I", boot, 44, 2)
struct.pack_into("<H", boot, 48, 1)
struct.pack_into("<H", boot, 50, 6)
boot[64] = 0x80
boot[66] = 0x29
struct.pack_into("<I", boot, 67, 0x4E454255)
boot[71:82] = b"NEBULA TEST"
boot[82:90] = b"FAT32   "
boot[510:512] = b"\x55\xaa"

fsinfo = bytearray(SECTOR)
struct.pack_into("<I", fsinfo, 0, 0x41615252)
struct.pack_into("<I", fsinfo, 484, 0x61417272)
struct.pack_into("<I", fsinfo, 488, 0xFFFFFFFF)
struct.pack_into("<I", fsinfo, 492, 0xFFFFFFFF)
fsinfo[508:512] = b"\x00\x00\x55\xaa"

fat = bytearray(FAT_SECTORS * SECTOR)
for cluster, value in enumerate((0x0FFFFFF8, 0x0FFFFFFF, 0x0FFFFFFF, 0x0FFFFFFF)):
    struct.pack_into("<I", fat, cluster * 4, value)

root = bytearray(SECTOR)
entry = bytearray(32)
entry[:11] = b"HELLO   TXT"
entry[11] = 0x20
struct.pack_into("<H", entry, 26, 3)
struct.pack_into("<I", entry, 28, 5)
root[:32] = entry

with image.open("r+b") as stream:
    stream.seek(0)
    stream.write(boot)
    stream.seek(SECTOR)
    stream.write(fsinfo)
    stream.seek(6 * SECTOR)
    stream.write(boot)
    stream.seek(7 * SECTOR)
    stream.write(fsinfo)
    for copy in range(FAT_COPIES):
        stream.seek((RESERVED + copy * FAT_SECTORS) * SECTOR)
        stream.write(fat)
    stream.seek(DATA_START * SECTOR)
    stream.write(root)
    stream.seek((DATA_START + 1) * SECTOR)
    stream.write(b"hello")

print(
    f"created FAT32 test image: {TOTAL_SECTORS} sectors, "
    f"{CLUSTERS} data clusters, {FAT_COPIES} FAT copies"
)
