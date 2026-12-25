#!/usr/bin/env python3
"""Build the x86_64 PC Alpine/musl/OpenRC rootfs artifact.

This is the PC counterpart to the older aarch64 image builders. It deliberately
produces a normal tar rootfs and a release manifest; Silver's current x86_64
Limine bring-up does not mount a disk rootfs yet, so the artifact is not called
bootable until the kernel rootfs handoff exists.
"""

from __future__ import annotations

import argparse
import os
import re
import shutil
import subprocess
import tarfile
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CACHE = Path("/tmp/werewolf-pc-alpine")
VERSION = "3.24.4"
ARCHIVE_URL = (
    f"https://dl-cdn.alpinelinux.org/alpine/v3.24/releases/x86_64/"
    f"alpine-minirootfs-{VERSION}-x86_64.tar.gz"
)
DEFAULT_OUTPUT = ROOT / "build/pc-alpine-x86_64"

OPENRC_INITTAB = """# WerewolfOS PC Alpine profile\n::sysinit:/sbin/openrc sysinit\n::respawn:/sbin/getty -L 115200 ttyS0 vt100\n::ctrlaltdel:/sbin/reboot\n::shutdown:/sbin/openrc shutdown\n"""
PROFILE = """profile=pc-alpine\ntarget=x86_64\nbase=alpine\nlibc=musl\ninit=openrc\nbootloader=limine\ndesktop=kde-plasma-wayland\ngraphics=wayland\nglibc_runtime=/opt/glibc\nstatus=rootfs-artifact\n"""


def fetch() -> Path:
    CACHE.mkdir(parents=True, exist_ok=True)
    archive = CACHE / f"alpine-minirootfs-{VERSION}-x86_64.tar.gz"
    if not archive.exists():
        print(f"download {ARCHIVE_URL}")
        with urllib.request.urlopen(ARCHIVE_URL, timeout=120) as response:
            archive.write_bytes(response.read())
    return archive


def install_openrc(rootfs: Path) -> None:
    """Install OpenRC into the x86_64 stage with Alpine's own apk tools."""
    apk_dir = CACHE / "apk"
    apk_dir.mkdir(parents=True, exist_ok=True)
    apk = apk_dir / "apk.static"
    if not apk.exists():
        index = urllib.request.urlopen(
            "https://dl-cdn.alpinelinux.org/alpine/latest-stable/main/x86_64/",
            timeout=120,
        ).read().decode()
        matches = re.findall(r'href="(apk-tools-static-[^"]+\.apk)"', index)
        if not matches:
            raise SystemExit("could not find Alpine apk-tools-static")
        package = urllib.request.urlopen(
            "https://dl-cdn.alpinelinux.org/alpine/latest-stable/main/x86_64/" + matches[-1],
            timeout=120,
        ).read()
        package_path = apk_dir / matches[-1]
        package_path.write_bytes(package)
        with tarfile.open(package_path, "r:gz") as archive:
            member = archive.getmember("sbin/apk.static")
            handle = archive.extractfile(member)
            if handle is None:
                raise SystemExit("apk-tools-static has no apk.static")
            apk.write_bytes(handle.read())
        apk.chmod(0o755)
    repositories = [
        "https://dl-cdn.alpinelinux.org/alpine/v3.24/main",
        "https://dl-cdn.alpinelinux.org/alpine/v3.24/community",
    ]
    rootfs.joinpath("etc/apk/keys").mkdir(parents=True, exist_ok=True)
    command = [
        str(apk), "--usermode", "--root", str(rootfs), "--initdb", "--no-scripts",
        "--keys-dir", str(rootfs / "etc/apk/keys"),
    ]
    for repository in repositories:
        command.extend(["-X", repository])
    command.extend(["add", "openrc"])
    subprocess.run(command, check=True)
    command = [
        str(apk), "--usermode", "--root", str(rootfs), "--no-scripts",
        "--keys-dir", str(rootfs / "etc/apk/keys"),
    ]
    for repository in repositories:
        command.extend(["-X", repository])
    command.extend(["add", "busybox-static"])
    subprocess.run(command, check=True)
    static = rootfs / "bin/busybox.static"
    if not static.exists():
        raise SystemExit("busybox-static package did not provide /bin/busybox.static")
    shutil.copyfile(static, rootfs / "sbin/init.static")


def add_bytes(root: Path, relative: str, payload: bytes, mode: int = 0o644) -> None:
    path = root / relative
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(payload)
    path.chmod(mode)


def build(output: Path, force: bool) -> None:
    rootfs = output / "rootfs"
    if force and output.exists():
        shutil.rmtree(output)
    output.mkdir(parents=True, exist_ok=True)
    if not rootfs.exists():
        rootfs.mkdir()
        with tarfile.open(fetch(), "r:gz") as archive:
            # Alpine's BusyBox applet links intentionally use absolute targets
            # such as /bin/busybox; preserve them in the staged rootfs.
            archive.extractall(rootfs, filter=lambda member, _path: member)
    if not (rootfs / "sbin/openrc").exists():
        install_openrc(rootfs)

    for directory in (
        "dev", "proc", "sys", "run", "tmp", "root", "home", "opt/glibc",
        "etc/runlevels/sysinit", "etc/runlevels/default", "var/log",
    ):
        (rootfs / directory).mkdir(parents=True, exist_ok=True)
    add_bytes(rootfs, "etc/inittab", OPENRC_INITTAB.encode())
    add_bytes(rootfs, "etc/werewolf-profile", PROFILE.encode())
    add_bytes(rootfs, "etc/apk/arch", b"x86_64\n")
    add_bytes(
        rootfs,
        "etc/apk/repositories",
        b"https://dl-cdn.alpinelinux.org/alpine/v3.24/main\n"
        b"https://dl-cdn.alpinelinux.org/alpine/v3.24/community\n",
    )
    add_bytes(
        rootfs,
        "etc/werewolf-kde-plan",
        b"Install on PC image: plasma-desktop kde-applications wayland\n"
        b"Compositor target: KWin Wayland\n"
        b"Display handoff: Limine GOP -> Silver userspace DRM service\n",
    )
    tar_path = output / "werewolf-pc-alpine-x86_64.tar"
    with tarfile.open(tar_path, "w") as archive:
        archive.add(rootfs, arcname=".")
    (output / "manifest.txt").write_text(
        "WerewolfOS PC Alpine image artifact\n"
        f"rootfs={tar_path.name}\n"
        "target=x86_64\nlibc=musl\ninit=openrc\n"
        "desktop=kde-plasma-wayland (planned package layer)\n"
        "kernel_handoff=required before booting this rootfs\n"
    )
    print(f"rootfs={rootfs}")
    print(f"archive={tar_path} bytes={tar_path.stat().st_size}")
    print("profile=pc-alpine x86_64 musl openrc kde-plasma-wayland")


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--output", default=str(DEFAULT_OUTPUT))
    parser.add_argument("--force", action="store_true")
    args = parser.parse_args()
    build(Path(args.output), args.force)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
