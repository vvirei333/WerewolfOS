#!/usr/bin/env bash
# Build a RAM-only Android boot image v4 for the Realme GT Neo 5 (ossi/SM8475).
#
# This script BUILDS ONLY. It never runs fastboot, never flashes, never
# unlocks a bootloader and never touches a device. The image is meant for
# `fastboot boot`, which loads it into RAM and leaves the flash untouched.
#
# Facts extracted from the stock RMX3706 image in out/ (read-only):
#   * stock boot.img is header v4, page size 4096, kernel_size 46634324,
#     ramdisk_size 1698305 (small first-stage ramdisk);
#   * vendor_boot.img is header v4, page 4096, kernel_addr 0x00008000,
#     ramdisk_addr 0x01000000, dtb_addr 0x01f00000, tags_addr 0x00000100;
#   * base vendor DTB is "qcom,cape-v2" with GICv3 at 0x17100000 and
#     debug GENI UART at 0x99c000 (stdout-path); DRAM base is 0x80000000
#     (hyp_mem starts at 0x80000000);
#   * stock boot cmdline is empty; vendor_boot cmdline disables the serial
#     console (msm_geni_serial.con_enabled=0), so the diagnostic image asks
#     for console=ttyMSM0,115200n8 explicitly.
#
# The exact physical address ABL hands the Image to is not measured on this
# unit yet. linker_ossi.ld defaults to 0x80008000 (DRAM base + the vendor_boot
# kernel_addr offset). The default fog-family stub is fail-closed: if ABL
# enters elsewhere it parks instead of copying blindly. Override with
# LINK_PA=0x... once the real hand-over PC is observed.
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$HERE/../.." && pwd)"
KERNEL="${KERNEL_DIR:-}"
if [ -z "$KERNEL" ]; then
    # Prefer the current Silver microkernel checkout (it carries the ossi
    # feature and native S3910 driver); fall back to the repo submodule.
    if [ -f "$ROOT/../Silver microkernel/Cargo.toml" ] && grep -q '^ossi = ' "$ROOT/../Silver microkernel/Cargo.toml"; then
        KERNEL="$ROOT/../Silver microkernel"
    else
        KERNEL="$ROOT/kernel"
    fi
fi
OUT="${OUT_DIR:-$HERE/out}"
mkdir -p "$OUT"

FEATURES="no_std,ossi,linux-abi"
SUFFIX="smoke"
for argument in "$@"; do
    case "$argument" in
        --autoreset) FEATURES="${FEATURES},fog-auto-reset"; SUFFIX="reset" ;;
        --android) FEATURES="${FEATURES},android-personality"; SUFFIX="android" ;;
        --plain) FEATURES="no_std,ossi,linux-abi"; SUFFIX="smoke" ;;
        *) echo "usage: $0 [--plain|--autoreset|--android]" >&2; exit 1 ;;
    esac
done

CARGO="${CARGO:-cargo}"
OBJCOPY="${OBJCOPY:-}"
if [ -z "$OBJCOPY" ]; then
    if command -v llvm-objcopy >/dev/null 2>&1; then
        OBJCOPY=llvm-objcopy
    elif command -v aarch64-linux-gnu-objcopy >/dev/null 2>&1; then
        OBJCOPY=aarch64-linux-gnu-objcopy
    else
        echo "error: install llvm-objcopy or an aarch64 objcopy" >&2
        exit 1
    fi
fi

cd "$KERNEL"
"$CARGO" build --release --target aarch64-unknown-none \
    --no-default-features --features "$FEATURES"

ELF="$KERNEL/target/aarch64-unknown-none/release/silver_microkernel"
IMAGE="$OUT/Image-ossi"
"$OBJCOPY" -O binary "$ELF" "$IMAGE"

python3 - "$IMAGE" <<'PY'
import struct, sys
from pathlib import Path
data = Path(sys.argv[1]).read_bytes()
if len(data) < 0x40 or data[0x38:0x3C] != b"ARM\x64":
    raise SystemExit("error: payload is not an arm64 Image")
size = struct.unpack_from("<Q", data, 0x10)[0]
text_off = struct.unpack_from("<Q", data, 0x8)[0]
print(f"Image: {len(data)} bytes, image_size=0x{size:x}, text_offset=0x{text_off:x}")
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
    -o "$OUT/boot-silver-${SUFFIX}.img"

python3 - "$OUT/boot-silver-${SUFFIX}.img" <<'PY'
import struct, sys
from pathlib import Path
data = Path(sys.argv[1]).read_bytes()
magic = data[:8]
kernel_size, ramdisk_size, os_version, header_size = struct.unpack_from("<4I", data, 8)
header_version, = struct.unpack_from("<I", data, 40)
if magic != b"ANDROID!" or header_version != 4 or header_size != 1584:
    raise SystemExit(f"error: bad boot v4 header magic={magic!r} version={header_version} header_size={header_size}")
if ramdisk_size != 0:
    raise SystemExit("error: diagnostic image should have an empty ramdisk")
if data[0x1000 + 0x38:0x1000 + 0x3C] != b"ARM\x64":
    raise SystemExit("error: kernel page does not carry the arm64 magic")
cmdline = data[44:44 + 1536].split(b"\0", 1)[0].decode("ascii", "replace")
print(f"boot v4: {len(data)} bytes, kernel={kernel_size}, ramdisk=0, cmdline={cmdline!r}")
PY

echo
echo "Built: $OUT/boot-silver-${SUFFIX}.img"
echo "Features: $FEATURES"
echo "Default link PA: 0x80008000, DRAM base: 0x80000000 (override LINK_PA/SILVER_LINK_PA if measured differently)"
echo
echo "No device operation was performed. To try it in RAM (requires unlocked bootloader):"
echo "  fastboot boot $OUT/boot-silver-${SUFFIX}.img"
