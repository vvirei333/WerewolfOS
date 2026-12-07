# xnu-loader: crosvm/Gunyah guest fixes

`0001-crosvm-guest-fdt.patch` adapts the arm64 XNU loader published by
[kido-sh/darwin](https://github.com/kido-sh/darwin) for the crosvm + Gunyah
guest on the Y700.

It contains three related fixes:

1. **RAM base from the shim config.** crosvm's Gunyah shim hands the payload
   (EDK2, then this loader) a tree whose `/memory` node is its own 4 MiB config
   window. The real payload base is `/config/kernel-address` (one 32-bit cell
   in the current shim DT). `dram-base` must use it.
2. **Live guest tree.** The EFI configuration table can still name the resource
   manager's pre-rewrite tree. With `XNU_LOADER_CROSVM_LIVE_FDT=ON` the loader
   prefers the guest FDT the shim writes at `0x80200000` (magic checked as raw
   bytes). It then prints the parsed values directly to the UART:
   `[fdt] live=... ram=... gicd=... gicr=... uart=... kind=...`.
3. **SBSA UART.** crosvm can expose an `arm,sbsa-uart` (PL011 subset), which
   XNU can drive; the loader's UART table now recognises it as PL011.

## Why

crosvm + Gunyah shim tree (observed):

```
memory { reg = <0x0 0x400000>; };              /* shim config window */
config { kernel-address = <0x80600000>; };     /* real payload RAM base */
intc   { compatible = "arm,gic-v3";
         reg = <0x3fff0000 0x10000 0x3ffd0000 0x20000>; };
U6_16550A@3f8 { compatible = "ns16550a"; ... };
```

The live tree at `0x80200000` has the same GIC/UART but `/memory` rewritten to
`0x80600000`. Observed after the patch:

```
[fdt] live=1 ram=80600000 gicd=3FFF0000 gicr=3FFD0000 uart=3F8 kind=2
DT: DRAM extent base=0x80600000 size=0x3F600000
DT: board uart 0x3F8 gic3 0x3FFF0000/0x3FFD0000 timer INTID 27
[EBS] jumping to kernel
```

`kind=2` is the 16550 path. Use `--serial hardware=sbsa` for a UART XNU can
drive; `hardware=serial` keeps the full loader log (the SBSA file backend
rotates to roughly the last 600 bytes).

## Build (aarch64)

```sh
# 1. gnu-efi for aarch64
git clone --depth 1 https://github.com/rhboot/gnu-efi
make -C gnu-efi ARCH=aarch64 CROSS_COMPILE=aarch64-linux-gnu-
make -C gnu-efi ARCH=aarch64 CROSS_COMPILE=aarch64-linux-gnu- \
     PREFIX=$PWD/gnu-efi-install install

# 2. loader
git clone --depth 1 https://github.com/kido-sh/darwin
cd darwin
git apply /path/to/0001-crosvm-guest-fdt.patch
cmake -S loader -B loader/build-crosvm \
  -DARCH=aarch64 -DLOADER_ARCH=aarch64 \
  -DXNU_LOADER_PLATFORM=qemuvirt \
  -DXNU_LOADER_CROSVM_LIVE_FDT=ON \
  -DGNU_EFI_DIR=$PWD/../gnu-efi-install \
  -DCMAKE_C_COMPILER=aarch64-linux-gnu-gcc \
  -DCMAKE_ASM_COMPILER=aarch64-linux-gnu-gcc \
  -DCMAKE_LINKER=aarch64-linux-gnu-ld \
  -DCMAKE_OBJCOPY=$(command -v aarch64-linux-gnu-objcopy)
cmake --build loader/build-crosvm -j4
```

CMake here does not relink the PE when only object files change; remove the
outputs before a rebuild:

```sh
rm -f loader/build-crosvm/xnu-loader.so loader/build-crosvm/xnu-loader.efi
cmake --build loader/build-crosvm -j4
```

## Install into the PureDarwin image

The ESP is partition 1 at byte offset `1048576`:

```sh
mcopy -o -i pd-arm64.img@@1048576 \
  loader/build-crosvm/xnu-loader.efi ::/EFI/BOOT/BOOTAA64.EFI
```

## Status

RAM/GIC/UART are now correct for the guest. XNU still goes silent after
`[EBS] jumping to kernel`; the next target is early platform setup (pmap /
GIC / timer) or a 16550/PL011 console driver, not the loader's RAM base.
