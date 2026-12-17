#!/bin/sh
# Read-only probe of a connected Android device; prints platform facts useful
# for bringing up the Silver kernel on that board. No su/root required.
set -eu
SERIAL=${1:?usage: $0 <adb-serial>}
adb -s "$SERIAL" shell '
echo "=== props";
for p in ro.product.model ro.product.device ro.board.platform ro.hardware ro.boot.hardware ro.soc.model ro.soc.manufacturer; do
  printf "%s=" "$p"; getprop "$p";
done
echo "=== uname"; uname -a
echo "=== input links";
for d in /sys/class/input/*; do
  [ -e "$d" ] || continue
  printf "%s -> %s\n" "$d" "$(readlink -f "$d" 2>/dev/null || true)"
done
echo "=== spi devices";
for d in /sys/bus/spi/devices/*; do
  [ -e "$d" ] || continue
  printf "%s driver=%s of_node=%s\n" "$d" "$(readlink "$d/driver" 2>/dev/null || echo none)" "$(readlink "$d/of_node" 2>/dev/null || echo none)"
done
echo "=== i2c devices"; ls /sys/bus/i2c/devices 2>/dev/null || true
echo "=== spi masters";
for d in /sys/class/spi_master/*; do [ -e "$d" ] && printf "%s -> %s\n" "$d" "$(readlink -f "$d" 2>/dev/null || true)"; done
echo "=== fdt (root-only values)";
ls /sys/firmware/devicetree/base 2>&1 | head -40
'
