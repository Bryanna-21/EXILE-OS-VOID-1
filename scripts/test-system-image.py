#!/usr/bin/env python3
"""Regression tests for deterministic Nebula NBI system-image packaging."""
from __future__ import annotations

import argparse
import importlib.util
import json
import struct
import tempfile
import unittest
from pathlib import Path

MODULE_PATH = Path(__file__).with_name("mk-system-image.py")
SPEC = importlib.util.spec_from_file_location("mk_system_image", MODULE_PATH)
assert SPEC is not None and SPEC.loader is not None
IMAGE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(IMAGE)


def fake_elf(elf_class: int, machine: int) -> bytes:
    header = bytearray(64)
    header[:4] = b"\x7fELF"
    header[4] = elf_class
    header[5] = 1
    header[6] = 1
    struct.pack_into("<H", header, 18, machine)
    return bytes(header)


def make_bundle(directory: Path, arch: str = "aarch64", output_name: str = "system.nbi") -> Path:
    elf_class, machine = (2, 183) if arch == "aarch64" else (1, 40)
    kernel_elf = directory / "kernel.elf"
    kernel_image = directory / "kernel.bin"
    init_elf = directory / "init.elf"
    kernel_elf.write_bytes(fake_elf(elf_class, machine))
    kernel_image.write_bytes(b"kernel-image-payload")
    init_elf.write_bytes(fake_elf(elf_class, machine))
    output = directory / output_name
    IMAGE.build(argparse.Namespace(
        arch=arch,
        kernel_elf=str(kernel_elf),
        kernel_image=str(kernel_image),
        init_elf=str(init_elf),
        output=str(output),
    ))
    return output


class SystemImageTests(unittest.TestCase):
    def test_build_is_byte_for_byte_deterministic_for_both_architectures(self) -> None:
        for arch in ("aarch64", "armv7"):
            with self.subTest(arch=arch), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                first = make_bundle(root, arch, "first.nbi").read_bytes()
                second = make_bundle(root, arch, "second.nbi").read_bytes()
                self.assertEqual(first, second)
                IMAGE.verify_file(root / "first.nbi")

    def test_verifier_rejects_payload_corruption(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            bundle = make_bundle(root)
            data = bytearray(bundle.read_bytes())
            data[-1] ^= 0x80
            bundle.write_bytes(data)
            with self.assertRaisesRegex(ValueError, "SHA-256 mismatch"):
                IMAGE.verify_file(bundle)

    def test_verifier_rejects_truncation_and_trailing_bytes(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            bundle = make_bundle(root)
            original = bundle.read_bytes()
            bundle.write_bytes(original[:-1])
            with self.assertRaisesRegex(ValueError, "range"):
                IMAGE.verify_file(bundle)
            bundle.write_bytes(original + b"unexpected")
            with self.assertRaisesRegex(ValueError, "trailing"):
                IMAGE.verify_file(bundle)

    def test_builder_rejects_architecture_mismatch(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            kernel = root / "kernel.elf"
            image = root / "kernel.bin"
            init = root / "init.elf"
            kernel.write_bytes(fake_elf(1, 40))
            image.write_bytes(b"image")
            init.write_bytes(fake_elf(1, 40))
            with self.assertRaisesRegex(ValueError, "architecture mismatch"):
                IMAGE.build(argparse.Namespace(
                    arch="aarch64",
                    kernel_elf=str(kernel),
                    kernel_image=str(image),
                    init_elf=str(init),
                    output=str(root / "bad.nbi"),
                ))

    def test_verifier_rejects_duplicate_component_names(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            payload = b"x"
            payload_offset = 4096
            manifest = {
                "format": "Nebula System Bundle",
                "version": IMAGE.VERSION,
                "components": [
                    {"name": "kernel-elf", "offset": payload_offset, "size": 1,
                     "sha256": IMAGE.sha256(payload)},
                    {"name": "kernel-elf", "offset": payload_offset, "size": 1,
                     "sha256": IMAGE.sha256(payload)},
                ],
            }
            encoded = IMAGE.canonical_json(manifest)
            path = root / "duplicate.nbi"
            header_and_manifest = IMAGE.HEADER.pack(IMAGE.MAGIC, IMAGE.VERSION, len(encoded)) + encoded
            padding = b"\\x00" * (payload_offset - len(header_and_manifest))
            path.write_bytes(header_and_manifest + padding + payload)
            with self.assertRaisesRegex(ValueError, "duplicate component"):
                IMAGE.verify_file(path)

    def test_verifier_rejects_overlapping_component_ranges(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            payload = b"xy"
            start = 4096
            manifest = {
                "format": "Nebula System Bundle",
                "version": IMAGE.VERSION,
                "components": [
                    {"name": "one", "offset": start, "size": 2, "sha256": IMAGE.sha256(payload)},
                    {"name": "two", "offset": start + 1, "size": 1, "sha256": IMAGE.sha256(b"y")},
                ],
            }
            encoded = IMAGE.canonical_json(manifest)
            path = root / "overlap.nbi"
            header_and_manifest = IMAGE.HEADER.pack(IMAGE.MAGIC, IMAGE.VERSION, len(encoded)) + encoded
            padding = b"\\x00" * (start - len(header_and_manifest))
            path.write_bytes(header_and_manifest + padding + payload)
            with self.assertRaisesRegex(ValueError, "overlapping"):
                IMAGE.verify_file(path)


if __name__ == "__main__":
    unittest.main(verbosity=2)
