#!/bin/sh
# Builds the freestanding zygote socket launcher (init replacement).
set -eu
root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
out=${1:-$root/build/bionic/zygote-launcher}
clang --target=aarch64-linux-gnu -O2 -ffreestanding -nostdlib -static -no-pie \
    -fno-stack-protector -fno-builtin -fno-pic -mgeneral-regs-only \
    -fuse-ld=lld -Wl,-e,_start -Wl,--build-id=none \
    -o "$out" "$root/scripts/bionic/zygote-launcher.c"
echo "zygote-launcher: $out"
