# xnu-loader: crosvm/Gunyah RAM base

`0001-crosvm-config-kernel-address.patch` fixes the arm64 XNU loader published
by [kido-sh/darwin](https://github.com/kido-sh/darwin) so it can be used as the
D1 payload on the Y700.

## Why

crosvm's Gunyah shim hands the payload (EDK2, then the XNU loader) a device
tree whose `/memory` node is **its own 4 MiB config window**:

```
memory { reg = <0x0 0x400000>; };
config { kernel-address = <0x80600000>; kernel-size = <0x400000>; };
```

The loader took `dram-base` from `/memory`, so XNU was told RAM starts at `0`
while the kernel was staged at `0x86600000`. `/config/kernel-address` is the
real payload RAM base (`0x80600000` on this crosvm layout), and it is the value
`dram-base` must carry.

The patch also logs the parsed values (`FDT: mem_reg=... kernel_addr=...`) so a
future shim change is visible in the first few lines of the serial log.

## Build (aarch64)

```sh
# 1. gnu-efi for aarch64
git clone --depth 1 https://github.com/rhboot/gnu-efi
make -C gnu-efi ARCH=aarch64 CROSS_COMPILE=aarch64-linux-gnu-
make -C gnu-efi ARCH=aarch64 CROSS_COMPILE=aarch64-linux-gnu- \
     PREFIX=$PWD/gnu-efi-install install

# 2. loader (qemuvirt is the profile PureDarwin's image already uses)
git clone --depth 1 https://github.com/kido-sh/darwin
cd darwin
git apply /path/to/0001-crosvm-config-kernel-address.patch
cmake -S loader -B loader/build-crosvm \
  -DARCH=aarch64 -DLOADER_ARCH=aarch64 \
  -DXNU_LOADER_PLATFORM=qemuvirt \
  -DGNU_EFI_DIR=$PWD/../gnu-efi-install \
  -DCMAKE_C_COMPILER=aarch64-linux-gnu-gcc \
  -DCMAKE_ASM_COMPILER=aarch64-linux-gnu-gcc \
  -DCMAKE_LINKER=aarch64-linux-gnu-ld \
  -DCMAKE_OBJCOPY=$(command -v aarch64-linux-gnu-objcopy)
cmake --build loader/build-crosvm -j4
```

CMake here does not relink the PE when only the object files change, so remove
the outputs before a rebuild:

```sh
rm -f loader/build-crosvm/xnu-loader.so loader/build-crosvm/xnu-loader.efi
cmake --build loader/build-crosvm -j4
```

## Install into the PureDarwin image

The image's ESP is partition 1 at byte offset `1048576`:

```sh
mcopy -o -i pd-arm64.img@@1048576 \
  loader/build-crosvm/xnu-loader.efi ::/EFI/BOOT/BOOTAA64.EFI
```

Then boot it under crosvm+Gunyah. Expected loader lines:

```
FDT: mem_reg=1 mem_len=8 kernel_addr=1 0x80600000 root=2/2
xnu window: 0x80600000 - 0xBFC00000
DT: DRAM extent base=0x80600000 size=0x3F600000
```
