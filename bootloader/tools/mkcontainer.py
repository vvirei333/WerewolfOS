#!/usr/bin/env python3
"""Pack silverboot and its payloads into one raw arm64 Image.

The container is appended after the loader, so the loader can find it by
scanning a bounded window after its own image. No pointer patching.

Format (little-endian):
  header: magic[8]="SBLD0001", u32 count, u32 reserved
  entry : name[32], u64 offset, u64 size, u64 load_pa, u32 kind, u32 flags
          offset is relative to the container start; flags bit0 = default.
"""
import argparse
import os
import struct
import subprocess
import sys
import tempfile
from pathlib import Path

MAGIC = b"SBLD0001"
HEADER = 16
ENTRY = 64


def is_elf(path: Path) -> bool:
    with open(path, "rb") as f:
        return f.read(4) == b"\x7fELF"


def to_binary(src: Path, dst: Path, objcopy: str) -> None:
    if is_elf(src):
        subprocess.run([objcopy, "-O", "binary", str(src), str(dst)], check=True)
    else:
        dst.write_bytes(src.read_bytes())


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--loader", required=True, help="silverboot ELF or raw Image")
    ap.add_argument("--add", action="append", default=[], metavar="NAME=PATH")
    ap.add_argument("--load", action="append", default=[], metavar="NAME=0xADDR")
    ap.add_argument("--default", help="name of the default entry")
    ap.add_argument("--kind", action="append", default=[], metavar="NAME=KIND")
    ap.add_argument("--out", required=True)
    ap.add_argument("--objcopy", default=os.environ.get("OBJCOPY", "llvm-objcopy"))
    args = ap.parse_args()

    loads = {}
    for item in args.load:
        name, value = item.split("=", 1)
        loads[name] = int(value, 0)
    kinds = {}
    for item in args.kind:
        name, value = item.split("=", 1)
        kinds[name] = int(value, 0)

    payloads = []
    for item in args.add:
        name, path = item.split("=", 1)
        p = Path(path)
        payloads.append((name, p))
    if not payloads:
        ap.error("at least one --add is required")

    with tempfile.TemporaryDirectory(prefix="silverboot-") as tmp:
        tmp = Path(tmp)
        loader_bin = tmp / "loader.bin"
        to_binary(Path(args.loader), loader_bin, args.objcopy)
        loader = bytearray(loader_bin.read_bytes())

        body = bytearray()
        entries = []
        for name, path in payloads:
            blob_path = tmp / (name + ".bin")
            to_binary(path, blob_path, args.objcopy)
            blob = blob_path.read_bytes()
            offset = HEADER + ENTRY * len(payloads) + len(body)
            # payloads start 16-byte aligned inside the container
            pad = (-offset) % 16
            body += b"\0" * pad
            offset += pad
            body += blob
            flags = 1 if name == args.default else 0
            entries.append((name, offset, len(blob), loads.get(name, 0), kinds.get(name, 0), flags))

        header = MAGIC + struct.pack("<II", len(entries), 0)
        table = bytearray()
        for name, offset, size, load, kind, flags in entries:
            raw = name.encode()[:31]
            table += raw + b"\0" * (32 - len(raw))
            table += struct.pack("<QQQII", offset, size, load, kind, flags)
        container = header + bytes(table) + bytes(body)

        # The raw Image starts at offset 0; align the container to 4 KiB.
        base = (len(loader) + 0xFFF) & ~0xFFF
        loader += b"\0" * (base - len(loader))
        total = len(loader) + len(container)

        # image_size at +0x10 tells the bootloader/ABL how much to reserve.
        if len(loader) >= 0x40:
            struct.pack_into("<Q", loader, 0x10, total)

        out = Path(args.out)
        out.write_bytes(bytes(loader) + container)
        print(f"silverboot image: {out} ({total} bytes, {len(entries)} payloads)")
        for name, offset, size, load, kind, flags in entries:
            print(f"  {name:20s} off=0x{offset:x} size=0x{size:x} load=0x{load:x} flags=0x{flags:x}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
