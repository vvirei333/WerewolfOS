#!/bin/sh
# Builds the freestanding EL0 helper that creates zygote's AF_UNIX sockets.
# It is static: the kernel execs it before the Android linker is running.
set -eu
root=$(CDPATH= cd -- "$(dirname -- "$0")/../../.." && pwd)
out=${1:-$root/build/android/zygote-socket}
mkdir -p "${out%/*}"
clang --target=aarch64-linux-gnu -nostdlib -static -fno-builtin \
    -fno-stack-protector -O2 -fuse-ld=lld -Wl,-e,_start \
    -o "$out" "$root/os/scripts/android/zygote-socket.c"
echo "zygote-socket: $out"
