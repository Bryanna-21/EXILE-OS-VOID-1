#!/usr/bin/env python3
"""Tests for release artifact inventory generation and verification."""
from __future__ import annotations

import importlib.util
import tempfile
import unittest
from pathlib import Path

SPEC = importlib.util.spec_from_file_location(
    "qualify_release_artifacts",
    Path(__file__).with_name("qualify-release-artifacts.py"),
)
assert SPEC and SPEC.loader
MODULE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MODULE)


class ReleaseArtifactTests(unittest.TestCase):
    def populate(self, root: Path) -> None:
        for name in MODULE.REQUIRED:
            path = root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(("fixture:" + name).encode())

    def test_inventory_round_trip_and_checksum_validation(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            self.populate(root)
            args = type("Args", (), {
                "root": str(root),
                "commit": "a" * 40,
                "version": "test-build",
            })()
            MODULE.create(args)
            MODULE.verify(root)
            target = root / MODULE.REQUIRED[0]
            target.write_bytes(b"changed")
            with self.assertRaisesRegex(ValueError, "SHA-256 mismatch"):
                MODULE.verify(root)

    def test_missing_architecture_component_is_rejected(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            self.populate(root)
            (root / MODULE.REQUIRED[-1]).unlink()
            args = type("Args", (), {
                "root": str(root),
                "commit": "b" * 40,
                "version": "test-build",
            })()
            with self.assertRaisesRegex(ValueError, "missing required"):
                MODULE.create(args)

    def test_invalid_commit_is_rejected(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            self.populate(root)
            args = type("Args", (), {
                "root": str(root),
                "commit": "not-a-commit",
                "version": "test-build",
            })()
            with self.assertRaisesRegex(ValueError, "full 40-character"):
                MODULE.create(args)


if __name__ == "__main__":
    unittest.main(verbosity=2)
