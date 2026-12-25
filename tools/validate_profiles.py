#!/usr/bin/env python3
"""Validate the checked-in WerewolfOS platform profile contract."""
from pathlib import Path
import sys
import tomllib

ROOT = Path(__file__).resolve().parent.parent
CONFIG = ROOT / "configs/werewolf-profiles.toml"
REQUIRED = {
    "pc-alpine": {"target": "x86_64", "bootloader": "limine", "base": "alpine", "libc": "musl", "init": "openrc", "desktop": "kde-plasma-wayland"},
    "arm64-android-gsi": {"target": "aarch64", "base": "crdroid-android-16-gsi", "libc": "bionic", "init": "android-init"},
}

def main() -> int:
    with CONFIG.open("rb") as handle:
        document = tomllib.load(handle)
    errors = []
    profiles = document.get("profiles", {})
    for name, expected in REQUIRED.items():
        profile = profiles.get(name)
        if profile is None:
            errors.append(f"missing profile: {name}")
            continue
        for key, value in expected.items():
            if profile.get(key) != value:
                errors.append(f"{name}.{key}: expected {value!r}, got {profile.get(key)!r}")
        for key, relative in profile.get("components", {}).items():
            path = ROOT / relative
            if relative.startswith("../"):
                path = ROOT.parent / relative[3:]
            if not path.exists():
                errors.append(f"{name}.{key}: missing {relative}")
    if document.get("compatibility", {}).get("glibc_root") != "/opt/glibc":
        errors.append("compatibility.glibc_root must remain /opt/glibc")
    if errors:
        print("\n".join(f"ERROR: {error}" for error in errors))
        return 1
    print("profiles=2")
    print("pc=x86_64 alpine musl openrc isolated-glibc kde-wayland limine")
    print("arm64=aarch64 crDroid-Android-16-GSI bionic android-init")
    print("compatibility=glibc isolated under /opt/glibc")
    return 0

if __name__ == "__main__":
    sys.exit(main())
