#!/usr/bin/env python3
"""Build and verify deterministic Nebula NBI v1 system bundles.

The bundle contains the Rust kernel ELF, raw boot payload, Zig init ELF, and a
small deterministic initramfs seed. The current kernel does not mount the
initramfs yet; packaging is not evidence of a runtime filesystem.
"""
from __future__ import annotations

import argparse
import hashlib
import io
import json
import struct
import tarfile
from pathlib import Path

MAGIC = b"NEBULAN1"
VERSION = 1
HEADER = struct.Struct("<8sII")
ABI_VERSION = 1


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def elf_machine(data: bytes) -> tuple[int, int]:
    if len(data) < 20 or data[:4] != b"\x7fELF" or data[5] != 1:
        raise ValueError("component is not a little-endian ELF file")
    elf_class = data[4]
    if elf_class not in (1, 2):
        raise ValueError("unsupported ELF class")
    machine = struct.unpack_from("<H", data, 18)[0]
    return elf_class, machine


def check_arch(data: bytes, arch: str, label: str) -> None:
    expected = (2, 183) if arch == "aarch64" else (1, 40)
    actual = elf_machine(data)
    if actual != expected:
        raise ValueError(
            f"{label} architecture mismatch: got ELF class/machine {actual}, "
            f"expected {expected} for {arch}"
        )


def make_initramfs(init_elf: bytes) -> bytes:
    services = {
        "abi_version": ABI_VERSION,
        "services": [
            {"name": "init", "path": "/bin/init", "restart": "never"}
        ],
        "status": "bootstrap-seed; kernel mount and service launch are not implemented",
    }
    apps = {"abi_version": ABI_VERSION, "applications": []}
    output = io.BytesIO()
    with tarfile.open(fileobj=output, mode="w", format=tarfile.USTAR_FORMAT) as archive:
        entries = [
            ("bin", b"", 0o755, tarfile.DIRTYPE),
            ("etc", b"", 0o755, tarfile.DIRTYPE),
            ("etc/nebula", b"", 0o755, tarfile.DIRTYPE),
            ("bin/init", init_elf, 0o755, tarfile.REGTYPE),
            (
                "etc/nebula/services.json",
                (json.dumps(services, sort_keys=True, separators=(",", ":")) + "\n").encode(),
                0o644,
                tarfile.REGTYPE,
            ),
            (
                "etc/nebula/apps.json",
                (json.dumps(apps, sort_keys=True, separators=(",", ":")) + "\n").encode(),
                0o644,
                tarfile.REGTYPE,
            ),
        ]
        for name, payload, mode, kind in entries:
            info = tarfile.TarInfo(name)
            info.type = kind
            info.mode = mode
            info.uid = info.gid = 0
            info.uname = info.gname = ""
            info.mtime = 0
            info.size = len(payload) if kind == tarfile.REGTYPE else 0
            archive.addfile(info, io.BytesIO(payload) if kind == tarfile.REGTYPE else None)
    return output.getvalue()


def canonical_json(value: object) -> bytes:
    return json.dumps(value, sort_keys=True, separators=(",", ":")).encode("utf-8")


def build(args: argparse.Namespace) -> None:
    kernel_elf = Path(args.kernel_elf).read_bytes()
    kernel_image = Path(args.kernel_image).read_bytes()
    init_elf = Path(args.init_elf).read_bytes()
    if not kernel_image:
        raise ValueError("raw kernel image is empty")
    check_arch(kernel_elf, args.arch, "kernel ELF")
    check_arch(init_elf, args.arch, "init ELF")
    initramfs = make_initramfs(init_elf)
    payloads = [
        ("kernel-elf", "application/x-elf", kernel_elf),
        ("kernel-image", "application/octet-stream", kernel_image),
        ("init-elf", "application/x-elf", init_elf),
        ("initramfs-seed", "application/x-tar", initramfs),
    ]
    manifest = {
        "format": "Nebula System Bundle",
        "version": VERSION,
        "architecture": args.arch,
        "boot_target": "qemu-virt",
        "init_abi_version": ABI_VERSION,
        "rootfs": {
            "component": "initramfs-seed",
            "format": "ustar",
            "runtime_mount_supported": False,
        },
        "components": [],
    }
    for name, media_type, payload in payloads:
        manifest["components"].append(
            {"name": name, "media_type": media_type, "offset": 0,
             "size": len(payload), "sha256": sha256(payload)}
        )
    encoded = b""
    for _ in range(8):
        encoded = canonical_json(manifest)
        offset = HEADER.size + len(encoded)
        changed = False
        for component in manifest["components"]:
            if component["offset"] != offset:
                component["offset"] = offset
                changed = True
            offset += component["size"]
        if not changed:
            break
    encoded = canonical_json(manifest)
    expected_offset = HEADER.size + len(encoded)
    for component in manifest["components"]:
        if component["offset"] != expected_offset:
            raise ValueError("manifest offset calculation did not converge")
        expected_offset += component["size"]
    output = Path(args.output)
    output.parent.mkdir(parents=True, exist_ok=True)
    with output.open("wb") as stream:
        stream.write(HEADER.pack(MAGIC, VERSION, len(encoded)))
        stream.write(encoded)
        for _, _, payload in payloads:
            stream.write(payload)
    verify_file(output)
    print(f"verified {output} ({output.stat().st_size} bytes, {args.arch})")


def verify_file(path: Path) -> None:
    data = path.read_bytes()
    if len(data) < HEADER.size:
        raise ValueError("truncated NBI header")
    magic, version, manifest_size = HEADER.unpack_from(data)
    if magic != MAGIC or version != VERSION:
        raise ValueError("unsupported NBI magic or version")
    manifest_end = HEADER.size + manifest_size
    if manifest_end > len(data):
        raise ValueError("truncated NBI manifest")
    manifest = json.loads(data[HEADER.size:manifest_end])
    if manifest.get("format") != "Nebula System Bundle" or manifest.get("version") != VERSION:
        raise ValueError("invalid NBI manifest identity")
    components = manifest.get("components")
    if not isinstance(components, list) or not components:
        raise ValueError("NBI manifest has no components")
    previous_end = manifest_end
    names: set[str] = set()
    for component in components:
        name = component["name"]
        offset = component["offset"]
        size = component["size"]
        if name in names:
            raise ValueError(f"duplicate component: {name}")
        names.add(name)
        if not isinstance(offset, int) or not isinstance(size, int) or size < 0:
            raise ValueError(f"invalid component range: {name}")
        end = offset + size
        if offset < previous_end or end < offset or end > len(data):
            raise ValueError(f"invalid or overlapping component range: {name}")
        payload = data[offset:end]
        if sha256(payload) != component["sha256"]:
            raise ValueError(f"SHA-256 mismatch: {name}")
        previous_end = end
    required = {"kernel-elf", "kernel-image", "init-elf", "initramfs-seed"}
    if names != required:
        raise ValueError("NBI required component set mismatch")
    if previous_end != len(data):
        raise ValueError("unexpected trailing bytes")


def verify(args: argparse.Namespace) -> None:
    verify_file(Path(args.image))
    print(f"verified {args.image}")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)
    builder = sub.add_parser("build", help="build a deterministic NBI bundle")
    builder.add_argument("--arch", choices=("aarch64", "armv7"), required=True)
    builder.add_argument("--kernel-elf", required=True)
    builder.add_argument("--kernel-image", required=True)
    builder.add_argument("--init-elf", required=True)
    builder.add_argument("--output", required=True)
    builder.set_defaults(run=build)
    verifier = sub.add_parser("verify", help="verify NBI structure and hashes")
    verifier.add_argument("--image", required=True)
    verifier.set_defaults(run=verify)
    args = parser.parse_args()
    try:
        args.run(args)
    except (OSError, ValueError, KeyError, json.JSONDecodeError) as error:
        parser.exit(2, f"error: {error}\n")


if __name__ == "__main__":
    main()
