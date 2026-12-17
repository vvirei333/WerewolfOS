#!/bin/sh
# Extract Realme GT Neo 5 stock OTA partitions and decompile the DTB/DTBO
# containing the Synaptics S3910 touch node. Big images stay in an optional
# workspace outside git; only small DTS/notes should be copied back.
set -eu
ZIP=${1:?usage: $0 <RMX3706 OTA zip> [outdir]}
HERE=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
OUT=${2:-"$HERE/out"}
mkdir -p "$OUT" "$OUT/payload"
if [ ! -f "$OUT/payload/payload.bin" ]; then
    unzip -p "$ZIP" payload.bin > "$OUT/payload/payload.bin"
fi
payload-dumper-go -o "$OUT" -p dtbo,vendor_boot,vendor_dlkm "$OUT/payload/payload.bin"
if [ -f "$OUT/vendor_boot.img" ]; then
    unpack_bootimg --boot_img "$OUT/vendor_boot.img" --out "$OUT/vendor_boot" >/dev/null || true
fi
find "$OUT" -maxdepth 3 -type f \( -name '*.dtb' -o -name 'dtb' -o -name '*.img' \) -print
for dtb in $(find "$OUT" -maxdepth 4 -type f \( -name '*.dtb' -o -name 'dtb' \)); do
    dtc -I dtb -O dts -o "${dtb%.dtb}.dts" "$dtb" 2>/dev/null || true
done
echo "extract-stock: inspect $OUT/*.dts for synaptics/s3910 nodes; copy only small facts into hardware.toml"
