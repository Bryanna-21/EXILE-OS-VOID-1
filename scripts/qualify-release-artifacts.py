#!/usr/bin/env python3
"""Create and verify a release-artifact inventory and SHA-256 checksum set."""
from __future__ import annotations

import argparse
import hashlib
import json
import re
from pathlib import Path, PurePosixPath

REQUIRED = (
    "aarch64/Image",
    "aarch64/nebula-mobile.elf",
    "aarch64/nebula-init.elf",
    "aarch64/nebula-mobile.nbi",
    "armv7/zImage",
    "armv7/nebula-mobile.elf",
    "armv7/nebula-init.elf",
    "armv7/nebula-mobile.nbi",
)
MANIFEST = "release/manifest.json"
CHECKSUMS = "release/SHA256SUMS"


def digest(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def inventory(root: Path) -> dict[str, str]:
    result: dict[str, str] = {}
    for path in sorted(root.rglob("*")):
        if path.is_symlink():
            raise ValueError(f"symlink is not allowed in release artifacts: {path}")
        if not path.is_file():
            continue
        rel = path.relative_to(root).as_posix()
        if rel not in (MANIFEST, CHECKSUMS):
            result[rel] = digest(path)
    return result


def create(args: argparse.Namespace) -> None:
    root = Path(args.root).resolve()
    if not re.fullmatch(r"[0-9a-f]{40}", args.commit):
        raise ValueError("commit must be a full 40-character lowercase Git SHA")
    files = inventory(root)
    missing = [name for name in REQUIRED if name not in files]
    if missing:
        raise ValueError("missing required release components: " + ", ".join(missing))
    metadata = {
        "format": "Nebula Release Artifact Inventory",
        "version": 1,
        "source_commit": args.commit,
        "release_version": args.version,
        "boot_target": "qemu-virt",
        "architectures": ["aarch64", "armv7"],
        "artifacts": files,
        "qualification_scope": "packaging and QEMU virt artifacts; not physical-device qualification",
    }
    release = root / "release"
    release.mkdir(parents=True, exist_ok=True)
    (root / MANIFEST).write_text(json.dumps(metadata, sort_keys=True, indent=2) + "\n", encoding="utf-8")
    (root / CHECKSUMS).write_text(
        "".join(f"{value}  {name}\n" for name, value in sorted(files.items())),
        encoding="utf-8",
    )
    verify(root)
    print(f"release inventory verified: {len(files)} files")


def verify(root: Path) -> None:
    root = root.resolve()
    metadata = json.loads((root / MANIFEST).read_text(encoding="utf-8"))
    if metadata.get("format") != "Nebula Release Artifact Inventory" or metadata.get("version") != 1:
        raise ValueError("unsupported release inventory format")
    if not re.fullmatch(r"[0-9a-f]{40}", metadata.get("source_commit", "")):
        raise ValueError("invalid source commit in release inventory")
    listed = metadata.get("artifacts")
    if not isinstance(listed, dict) or not listed:
        raise ValueError("release inventory has no artifacts")
    if any(name not in listed for name in REQUIRED):
        raise ValueError("release inventory is missing required architecture components")
    for name, expected in listed.items():
        rel = PurePosixPath(name)
        if rel.is_absolute() or ".." in rel.parts or not isinstance(expected, str) or not re.fullmatch(r"[0-9a-f]{64}", expected):
            raise ValueError(f"invalid inventory entry: {name}")
        path = root.joinpath(*rel.parts)
        if not path.is_file() or path.is_symlink():
            raise ValueError(f"missing or unsafe artifact: {name}")
        if digest(path) != expected:
            raise ValueError(f"SHA-256 mismatch: {name}")
    actual = inventory(root)
    if actual != listed:
        raise ValueError("artifact inventory does not match files present under dist/")
    checksum_lines = (root / CHECKSUMS).read_text(encoding="utf-8").splitlines()
    expected_lines = [f"{value}  {name}" for name, value in sorted(listed.items())]
    if checksum_lines != expected_lines:
        raise ValueError("SHA256SUMS does not match release inventory")
    print(f"verified {len(listed)} release artifacts for {metadata['source_commit']}")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)
    builder = sub.add_parser("create")
    builder.add_argument("--root", default="dist")
    builder.add_argument("--commit", required=True)
    builder.add_argument("--version", default="development")
    builder.set_defaults(run=lambda a: create(a))
    checker = sub.add_parser("verify")
    checker.add_argument("--root", default="dist")
    checker.set_defaults(run=lambda a: verify(Path(a.root)))
    args = parser.parse_args()
    try:
        args.run(args)
    except (OSError, ValueError, json.JSONDecodeError) as error:
        parser.exit(2, f"error: {error}\n")


if __name__ == "__main__":
    main()
