#!/usr/bin/env bash
# Build a RAM-only Android boot image v4 for the Lenovo Y700 (TB321FU/kirby).
#
# This script BUILDS ONLY. It never runs fastboot, never flashes, never
# unlocks anything. The image is meant for `fastboot boot`, which loads it
# into RAM and leaves the flash untouched.
#
# Facts measured on the unit (2026-12-07):
#   * stock boot images are v4 with a 64-byte arm64 Image and no ramdisk;
#   * the bootloader enters the kernel at physical 0xa801_0000 (stable across
#     reboots, matching the stock "Kernel code" range);
#   * the first page-table window is 1 GiB at 0x8000_0000;
#   * the live FDT names GICv3 at 0x1710_0000/GICR 0x1718_0000, the GENI
#     debug UART at 0x089c_0000, and ramoops at 0xa200_0000 (pmsg at
#     0xa220_0000). The kernel reads all of it at boot; none of it is
#     hardcoded in the board profile.
#
# The default build writes milestones to the ramoops pmsg zone and arms a
# 30 s PSCI reset, so a bring-up run returns to Android by itself and the log
# can be read from /sys/fs/pstore afterwards.
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$HERE/../.." && pwd)"
KERNEL="${KERNEL_DIR:-$ROOT/kernel}"
OUT="${OUT_DIR:-$HERE/out}"
mkdir -p "$OUT"

FEATURES="no_std,kirby,fog-ram-log,fog-auto-reset"
SUFFIX="log-reset"
for argument in "$@"; do
    case "$argument" in
        --no-autoreset) FEATURES="${FEATURES},fog-noop" ; SUFFIX="log" ;;
        --plain) FEATURES="no_std,kirby" ; SUFFIX="plain" ;;
        *) echo "usage: $0 [--no-autoreset|--plain]" >&2; exit 1 ;;
    esac
done
# `--no-autoreset` must not add a feature that does not exist; strip it.
FEATURES="${FEATURES//,fog-noop/}"

CARGO="${CARGO:-cargo}"
OBJCOPY="${OBJCOPY:-}"
if [ -z "$OBJCOPY" ]; then
    if command -v llvm-objcopy >/dev/null 2>&1; then
        OBJCOPY=llvm-objcopy
    elif command -v aarch64-linux-gnu-objcopy >/dev/null 2>&1; then
        OBJCOPY=aarch64-linux-gnu-objcopy
    elif command -v aarch64-none-elf-objcopy >/dev/null 2>&1; then
        OBJCOPY=aarch64-none-elf-objcopy
    else
        echo "error: install llvm-objcopy or an aarch64 objcopy" >&2
        exit 1
    fi
fi

# The bootloader's fixed entry slot and the mapped window start. Both are
# build parameters; the linker script uses DEFINED() guards so a normal fog
# or QEMU build is unaffected.
export SILVER_LINK_PA=0xa8010000
export SILVER_DRAM_BASE=0x80000000

cd "$KERNEL"
"$CARGO" build --release --target aarch64-unknown-none \
    --no-default-features --features "$FEATURES"

ELF="$KERNEL/target/aarch64-unknown-none/release/silver_microkernel"
IMAGE="$OUT/Image-kirby"
"$OBJCOPY" -O binary "$ELF" "$IMAGE"

python3 - "$IMAGE" <<'PY'
import struct
import sys
from pathlib import Path
data = Path(sys.argv[1]).read_bytes()
if len(data) < 0x40 or data[0x38:0x3C] != b"ARM\x64":
    raise SystemExit("error: payload is not an arm64 Image")
size = struct.unpack_from("<Q", data, 0x10)[0]
print(f"Image: {len(data)} bytes, image_size=0x{size:x}, text_offset="
      f"0x{struct.unpack_from('<Q', data, 0x8)[0]:x}")
PY

if ! command -v mkbootimg >/dev/null 2>&1; then
    echo "error: mkbootimg not found (android-tools)" >&2
    exit 1
fi
: > "$OUT/empty_ramdisk"

mkbootimg \
    --header_version 4 \
    --pagesize 4096 \
    --kernel "$IMAGE" \
    --ramdisk "$OUT/empty_ramdisk" \
    --os_version 0.0.0 \
    --os_patch_level 0 \
    --cmdline "console=ttyMSM0,115200n8" \
    -o "$OUT/boot-${SUFFIX}.img"

python3 - "$OUT/boot-${SUFFIX}.img" <<'PY'
import struct
import sys
from pathlib import Path
data = Path(sys.argv[1]).read_bytes()
kernel_size, ramdisk_size, _, header_size = struct.unpack_from("<4I", data, 8)
version, = struct.unpack_from("<I", data, 40)
if data[:8] != b"ANDROID!" or version != 4 or header_size != 1584:
    raise SystemExit("error: mkbootimg did not produce a v4 header")
if ramdisk_size != 0:
    raise SystemExit("error: this board needs an empty ramdisk")
if data[0x1000 + 0x38:0x1000 + 0x3C] != b"ARM\x64":
    raise SystemExit("error: kernel page does not carry the arm64 magic")
print(f"boot v4: {len(data)} bytes, kernel={kernel_size}, ramdisk=0")
PY

echo
echo "Built: $OUT/boot-${SUFFIX}.img"
echo "Features: $FEATURES"
echo "Link: 0xa8010000, DRAM base: 0x80000000"
echo
echo "No device operation was performed. To try it in RAM:"
echo "  fastboot boot $OUT/boot-${SUFFIX}.img"
