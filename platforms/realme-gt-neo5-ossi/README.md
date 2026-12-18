# Realme GT Neo 5 (`ossi`, SM8475) platform

Target for the next hardware port after the QEMU/GSI bring-up. This folder
holds only platform data, configs and extraction helpers; big stock images
stay out of git.

## What was identified on the live device (2026-12-17)

Read-only `adb shell` probes on `2c0f09d9` (Android 16 GSI, SELinux enforcing,
no root shell in PATH):

- `ro.product.device=ossi`, `ro.board.platform=taro`, `ro.soc.model=SM8475`,
  `ro.hardware=qcom`, vendor kernel `5.10.149-android12-9`.
- Touch controller is on **SPI**: `/sys/bus/spi/devices/spi0.0` binds driver
  `synaptics-s3910` on `990000.spi` (QUPv3 SE), device-tree node
  `/soc/spi@990000/synaptics_tcm@0` (Synaptics TCM protocol). It creates two
  input devices (`/sys/class/input/input5`, `input6` → `event5`, `event6`).
- The second SPI device `spi1.0` on `88c000.spi` (`/soc/spi@88c000/consumerIr@0`)
  binds `oplus_kookong_ir_spi` (IR blaster).
- Input sysfs attributes (`name`, `id/*`, `capabilities/*`, FDT files) are
  root-only under SELinux, so the register map comes from the stock firmware
  DTBO and vendor modules.
- **Stock extraction done (2026-12-17):** `touch-synaptics-s3910.dts` has the
  actual S3910 node from `dtbo.img`: SPI `spi@990000` (QUPv3 SE4, reg
  `0x990000+0x4000`, GIC SPI `0x25d` type 4), max 12 MHz (15 MHz HBP), IRQ
  GPIO 21 (`0x15`, flags `0x2008`), reset GPIO 20 (`0x14`, flags `0x01`),
  enable-1v8 GPIO 97 (`0x61`), panel 1240x2772, tx/rx 16x36, supplies
  `L3C`/`L4H`, SPI pins GPIO16/17/18 + CS GPIO19 (`qup4`). `vendor-modules.txt`
  lists `synaptics_tcm2.ko` + `oplus_bsp_tp_tcm_S3910.ko` (in `vendor_dlkm`
  ext2 `/lib/modules`), inspected only for protocol recovery.

## How to extract Realme drivers and board data

1. **Stock OTA** (`RMX3706_11_A_OTA_0450_all_kfXLEj_CN.zip`) is an A/B OTA:
   it contains `payload.bin`. Extract only the partitions needed for board
   support:
   ```sh
   platforms/realme-gt-neo5-ossi/tools/extract-stock.sh RMX3706_11_A_OTA_0450_all_kfXLEj_CN.zip
   ```
2. **DTBO / vendor_boot**:
   - decompress vendor_boot (`unpack_bootimg --boot_img ...`), extract the
     DTB(s) and run `dtc -I dtb -O dts -o board.dts <dtb>`; look for
     `synaptics` / `s3910` SPI node, reset/IRQ GPIOs and SPI frequency;
   - dtbo partitions are usually concatenated DTBs; split them with
     `/home/silver/.cache/silver-os/...` helper or `tools/fdt_dump.py`
     (WerewolfOS) and convert the matching overlay to DTS.
3. **Vendor driver source/module**: `vendor_dlkm.img` is EROFS; list with
   `dump.erofs --ls --path=/ vendor_dlkm.img` or `fsck.erofs --extract=...`.
   Realme uses a GPL `synaptics-s3910` driver; get the matching source via
   Realme/OPPO open-source release or inspect the `.ko` symbols/strings for
   the SPI protocol and register map. Do not copy vendor blobs into the kernel;
   reimplement the minimal evdev protocol in Silver `drivers/input/`.
4. **Live device checks** (root or userdebug needed): `/sys/class/input/input*/name`,
   `capabilities/abs`, `/sys/firmware/fdt`, `/proc/bus/input/devices`; without
   root they return `Permission denied` under SELinux.
5. **Silver native driver (implemented):**
   - `drivers/input/synaptics_s3910.rs` binds the enabled
     `synaptics-s3910` DT node, derives SE/GCC/TLMM/GPIO/panel facts from
     the live tree (with SM8475 fallbacks logged), enables QUPv3 wrap1 SE4
     clocks, talks GENI SPI FIFO mode, resets the controller, runs
     TouchComm IDENTIFY / GET_APPLICATION_INFO / GET_TOUCH_REPORT_CONFIG,
     and parses REPORT_TOUCH through the device report bytecode;
   - `kernel/iokit/osk.rs` selects this driver when the live tree describes
     Synaptics TCM and otherwise keeps the Novatek NT36525B path, so the
     Redmi keyboard port is unchanged;
   - `cargo build --release --target aarch64-unknown-none
     --no-default-features --features no_std,fog,fog-auto-reset,linux-abi,android-personality`
     succeeds and `cargo test --lib` reports 290 passed / 0 failed.
     Hardware verification on the Realme still requires booting Silver
     there; the protocol constants came from the extracted DTBO and the
     GPL Synaptics TCM SPI driver.

## Files

- `hardware.toml` — machine-readable profile and discovered bus/driver facts.
- `device-probe-2026-12-17.txt` — saved read-only live-device probe output.
- `tools/probe-live.sh` — reproducible read-only `adb` probe (no root).
- `tools/extract-stock.sh` — host extraction helper for OTA partitions and DTS.
- `touch-synaptics-s3910.dts` — extracted SPI controller + touch overlay +
  pinctrl nodes from stock `dtbo.img`/`vendor_boot` DTB.
- `vendor-modules.txt` — module names/dependencies found in stock `vendor_dlkm`.
- `out/` — local extracted stock images and decompiled DTBs (ignored; never
  commit raw firmware). Contains `dtbo_dtbs/*.dts`, `base-vendor_boot.dts`,
  `vendor_dlkm.img` (ext2), `dtbo.img`, `vendor_boot/` for direct inspection.


## GPU / Adreno 730v3 and Android host drivers

The Realme platform keeps the stock GPU fact base as data instead of a second
bare-metal driver:

- `gpu-adreno730.dts` — verbatim `kgsl-smmu@3da0000`, `qcom,kgsl-3d0@3d00000`
  (Adreno730v3, chipid `0x7030002`, 13 power levels 220–900 MHz, 7 register
  ranges, 2 IRQs, `zap-shader` memory region), `kgsl-iommu@3da0000` and
  `gmu@3d69000` nodes extracted from the stock `vendor_boot` DTB.
- `gpu-probe-live.txt` — read-only live probe (`tools/probe-gpu.sh`):
  `ro.hardware.egl=adreno`, `ro.hardware.vulkan=adreno`, SurfaceFlinger
  `GLES: Qualcomm, Adreno (TM) 730, OpenGL ES 3.2`, `/dev/kgsl-3d0`,
  `/dev/dri/card0`, `/dev/dri/renderD128`, and the vendor EGL/GLES/Vulkan libs.
- `hardware.toml` `[gpu]` / `[host_drivers]` sections — machine-readable
  profile and bridge contract.

SilverAPK does not reimplement KGSL in the guest. In the app sandbox all
Android host drivers are reached straight from `libskernel.so`:

| Host subsystem | Bridge in `libskernel.so` |
|---|---|
| Display + touch + keys | APK shared-memory device `files/root/dev/display` mapped by `SYS_HOST_DISPLAY_MAP` (130) |
| GPU | `runtime/skernel/host_drivers.h`: `dlopen("libEGL.so")` / `libGLESv2.so`, EGL pbuffer + GLES context; `SYS_HOST_GPU_INFO` (131) and `SYS_HOST_GPU_CLEAR` (132) |
| Driver inventory | `SYS_HOST_DRIVER_INFO` (133) |
| Network / files | host socket bridge and app sandbox filesystem syscalls |

Verified in the app sandbox (uid 10367, `run-as dev.silver.shell`, no root):
`host_egl=1.5 vendor=Qualcomm renderer=Adreno (TM) 730 version=OpenGL ES 3.2
V@0615.60`; `glClearColor/glClear/glFinish/glReadPixels` with
`0x8041D07B` returned `0x8041D07B` (`host-gpu-probe-live.txt`). This is the
same host Adreno path already rendering SystemUI/Compose via HWUI; no vendor
`.ko`/firmware blobs are committed (firmware under `/vendor/firmware` is
root-only on the stock device).

## RAM-only boot image build (offline, 2026-12-17)

`build_boot_image.sh` builds a non-destructive `fastboot boot` diagnostic
image (v4 header, 4096-byte pages, empty ramdisk, `console=ttyMSM0,115200n8`)
using the `ossi` kernel feature (DRAM base `0x80000000`, default link PA
`0x80008000`; override `SILVER_LINK_PA`/`SILVER_DRAM_BASE` once the real ABL
hand-over is measured). It builds only and never runs fastboot or flashes.

```sh
platforms/realme-gt-neo5-ossi/build_boot_image.sh
# offline verification output:
#   Image: 4412840 bytes, image_size=0x4b4000, text_offset=0x0
#   boot v4: 4419584 bytes, kernel=4412840, ramdisk=0, cmdline='console=ttyMSM0,115200n8'
```

Hardware boot/console confirmation still requires an unlocked bootloader and
`fastboot boot out/boot-silver-smoke.img` (RAM only, no flash). That device
operation has not been performed; the Realme remains untouched.
