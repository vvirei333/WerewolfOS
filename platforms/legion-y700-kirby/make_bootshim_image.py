#!/usr/bin/env python3
"""Package a Silver arm64 Image in the proven Kirby/UniXNU BootShim container.

The Y700 bootloader accepts a v3 boot image whose `kernel` is a gzip stream of:

    112-byte relocation shim  +  4 MiB payload

The shim (from the proven UEFI boot image) copies the 4 MiB payload to a
physical address and jumps there, preserving x0 (the device-tree pointer).
For Silver we patch that destination to the kernel link address and put our
Image after the shim, so the bootloader's own gzip decompression plus this
shim is all the "loader" the kernel needs.

Nothing here touches a device. The output is still a `fastboot boot` image.

Inputs:
  --kernel   raw arm64 Image (objcopy of the Kirby-linked ELF)
  --template proven v3 boot image whose header we clone (header_size 1596)
  --shim     the 112-byte shim (original/bootshim.bin)
  --dest     copy destination, default 0xa8010000
  --padding  payload size, default 0x400000 (the shim copies exactly this)
"""
import argparse
import gzip
import io
import struct
from pathlib import Path

SHIM_SIZE = 112
SHIM_DEST_OFF = 8
SHIM_SIZE_OFF = 0x10


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--kernel", type=Path, required=True)
    parser.add_argument("--template", type=Path, required=True)
    parser.add_argument("--shim", type=Path, required=True)
    parser.add_argument("--dest", type=lambda s: int(s, 0), default=0xA8010000)
    parser.add_argument("--payload", type=lambda s: int(s, 0), default=0x400000)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()

    shim = bytearray(args.shim.read_bytes())
    if len(shim) != SHIM_SIZE:
        raise SystemExit(f"shim must be {SHIM_SIZE} bytes, got {len(shim)}")
    struct.pack_into("<Q", shim, SHIM_DEST_OFF, args.dest)
    # The size literal must match the payload we build.
    struct.pack_into("<Q", shim, SHIM_SIZE_OFF, args.payload)

    image = args.kernel.read_bytes()
    if len(image) + SHIM_SIZE > args.payload:
        raise SystemExit(
            f"kernel {len(image)} + shim does not fit in {args.payload:#x}"
        )
    if image[0x38:0x3C] != b"ARM\x64":
        raise SystemExit("kernel is not an arm64 Image")
    payload = bytes(shim) + image + b"\0" * (args.payload - SHIM_SIZE - len(image))

    buffer = io.BytesIO()
    with gzip.GzipFile(fileobj=buffer, mode="wb", mtime=0) as stream:
        stream.write(payload)
    compressed = buffer.getvalue()

    template = args.template.read_bytes()
    if template[:8] != b"ANDROID!":
        raise SystemExit("template is not an Android boot image")
    if len(template) < 0x1000:
        raise SystemExit("template is smaller than one page")
    header_version, = struct.unpack_from("<I", template, 40)
    if header_version != 3:
        raise SystemExit(f"template must be v3, got v{header_version}")

    # Clone the proven header and replace the kernel payload. Keeping the
    # template's 96 MiB length mirrors the image that was physically booted;
    # a shorter file is also possible when the header is v3.
    output = bytearray(len(template))
    output[:0x1000] = template[:0x1000]
    if 0x1000 + len(compressed) > len(output):
        output = bytearray(0x1000 + len(compressed))
        output[:0x1000] = template[:0x1000]
    struct.pack_into("<I", output, 8, len(compressed))
    struct.pack_into("<I", output, 12, 0)
    output[0x1000:0x1000 + len(compressed)] = compressed

    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_bytes(output)
    print(
        f"wrote {args.output} ({len(output)} bytes): "
        f"gzip {len(compressed)} bytes, dest {args.dest:#x}, "
        f"payload {args.payload:#x}"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
