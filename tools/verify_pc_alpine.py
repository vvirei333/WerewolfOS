#!/usr/bin/env python3
"""Verify the generated PC rootfs artifact has the required base contract."""

from pathlib import Path
import argparse
import tarfile

REQUIRED = {
    "./sbin/init",
    "./etc/inittab",
    "./etc/werewolf-profile",
    "./etc/werewolf-kde-plan",
    "./lib/ld-musl-x86_64.so.1",
    "./bin/busybox",
    "./sbin/init.static",
}


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("archive", type=Path)
    args = parser.parse_args()
    with tarfile.open(args.archive, "r:") as archive:
        names = set(archive.getnames())
        missing = sorted(REQUIRED - names)
        if missing:
            raise SystemExit("missing: " + ", ".join(missing))
        profile = archive.extractfile("./etc/werewolf-profile")
        text = profile.read().decode() if profile else ""
    for expected in ("target=x86_64", "libc=musl", "init=openrc"):
        if expected not in text:
            raise SystemExit(f"profile missing {expected}")
    print(f"verified={args.archive}")
    print("rootfs=Alpine x86_64 musl OpenRC")
    print("init=/sbin/init")
    print("kde=Wayland package plan present")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
