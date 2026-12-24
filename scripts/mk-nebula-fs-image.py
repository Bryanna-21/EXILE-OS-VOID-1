#!/usr/bin/env python3
"""Create a blank, correctly formatted NebulaFS v1 test image."""
from pathlib import Path
import struct
import sys

if len(sys.argv) != 2:
    raise SystemExit(f"usage: {sys.argv[0]} IMAGE")

image = Path(sys.argv[1])
sector_size = 512
image_size = 16 * 1024 * 1024
sectors = image_size // sector_size
if not image.exists() or image.stat().st_size != image_size:
    raise SystemExit("image must already be a 16 MiB file")

superblock = bytearray(sector_size)
superblock[:8] = b"NEBFS001"
struct.pack_into("<I", superblock, 8, 1)
struct.pack_into("<I", superblock, 12, 32)
struct.pack_into("<Q", superblock, 16, sectors)
checksum = 0x811C9DC5
for value in superblock[:24]:
    checksum = ((checksum ^ value) * 0x01000193) & 0xFFFFFFFF
struct.pack_into("<I", superblock, 24, checksum)

with image.open("r+b") as stream:
    stream.seek(0)
    stream.write(superblock)
