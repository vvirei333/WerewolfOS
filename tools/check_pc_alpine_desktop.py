#!/usr/bin/env python3
"""Check the checked-in PC desktop package set against Alpine v3.24 indexes."""
from __future__ import annotations

import io
import tarfile
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
REPO = "https://dl-cdn.alpinelinux.org/alpine/v3.24"


def index(repo: str) -> set[str]:
    url = f"{REPO}/{repo}/x86_64/APKINDEX.tar.gz"
    data = urllib.request.urlopen(url, timeout=60).read()
    archive = tarfile.open(fileobj=io.BytesIO(data), mode="r:gz")
    contents = archive.extractfile("APKINDEX")
    assert contents is not None
    return {line[2:] for line in contents.read().decode().splitlines() if line.startswith("P:")}


def main() -> int:
    manifests = ("pc-alpine-desktop-packages.txt", "pc-alpine-installer-packages.txt")
    package_sets = {
        name: [
            line.strip()
            for line in (ROOT / "tools" / name).read_text().splitlines()
            if line.strip() and not line.lstrip().startswith("#")
        ]
        for name in manifests
    }
    available = index("main") | index("community")
    packages = set().union(*map(set, package_sets.values()))
    missing = sorted(packages - available)
    print(f"Alpine v3.24 x86_64: {sum(map(len, package_sets.values()))} requested entries, {len(packages)} unique packages")
    for name, items in package_sets.items():
        print(f"{name}: {len(items)}")
    if missing:
        print("missing: " + ", ".join(missing))
        return 1
    print("all package names resolve in main/community")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
