# Y700 (TB321FU / kirby) — hardware map extracted from the device's own DTB

Source: our own backups, no device access needed.

- `y700-restore/backup/dtbo_a.img` → DTBO container (big-endian header, 72 entries).
  Entry `36_00000000.dtb` is **“Qualcomm Technologies, Inc. Kirby QRD”**,
  `qcom,board-id = <0x3000b 0>`, `qcom,msm-id = <0x22d 0x20000 0x22d 0x10000 0x241 0x20000 0x241 0x10000>`.
- `y700-restore/backup/vendor_boot_a.img` → `dtb` member is a container of 11 base DTBs.
  `b04.dtb` is **“Pineapple v2 SoC”** (the SM8650 base tree).

Extracted copies:
`New Volume/Y700-PORT/artifacts/dtb/{kirby_qrd_overlay.dts,pineapple_v2_base.dts,vendor_boot_dtb.img}`

## Confirmed addresses (SM8650 “pineapple”)

| Block | Address | Notes |
|---|---|---|
| UFS host | `0x01d84000` +0x3000 | plus `0x1d88000/0x8000`, `0x1d90000/0x9000`, `0x1da5000/0x2000`, `0x1da4000/0x10` |
| GIC distributor | `0x17100000` | `interrupt-controller@17100000` |
| GIC ITS | `0x17140000` | `msi-controller@17140000` |
| Debug UART | `0x089c000` | `qcom,qup_uart@89c000`, SE `0x08c0000`, `115200n8` |
| MDSS | `0x0ae00000` | `qcom,mdss_mdp@ae00000` |
| DSI ctrl0 / PHY0 | `0x0ae94000` / `0x0ae95500` | |
| DSI ctrl1 / PHY1 | `0x0ae96000` / `0x0ae97500` | |
| TLMM | from base DTS | touch GPIOs below |

## Display

Panels present in the Kirby overlay:

- `dsi_kirby_nt36523_boe_dsc_hyper_vid`
- `dsi_kirby_nt36523_boe_dsc_vid`
- `dsi_kirby_nt36523_csot_dsc_vid`

All DSC, video mode. Y700 panel: 1600×2560.

## Touch

`novatek@0` on `qupv3_se4` SPI:

- `compatible = "novatek,NVT-ts-spi"`
- `spi-max-frequency = <0x927c00>` (9.6 MHz)
- `novatek,reset-gpio = <&tlmm 0xa1 0x00>`
- `novatek,irq-gpio   = <&tlmm 0xa2 0x2001>`
- `novatek,pen-support`
- IC config strings `novatek-mp-criteria-607B` / `6082`

This is a **Novatek** touch controller, same vendor family as sheng's
`ShengNovatekTouch` (NT36532). Good starting point for a Y700 driver.

## Consequence for the macOS 27 port

- `sheng` already uses UFS host `0x1d84000`; the Y700 uses the same base with
  extra register windows and a different PHY layout — the driver needs the
  region list above.
- Early console for bring-up: **UART `0x089c000`**, not the QEMU PL011.
- Board id / msm-id must match Kirby QRD when the ADT is generated.

## How this was produced

```bash
# DTBO (big-endian header!)
python3 - <<'PY'
import struct
d=open('dtbo_a.img','rb').read()
magic,total,hsize,esize,count,eoff,psize,ver=struct.unpack_from('>8I',d,0)
for i in range(count):
    sz,off,dtid,rev=struct.unpack_from('>4I',d,eoff+i*esize)
    open(f'{i:02d}.dtb','wb').write(d[off:off+sz])
PY

# vendor_boot dtb container: scan 0xd00dfeed, take BE size at +4
# then: dtc -f -I dtb -O dts -o out.dts in.dtb
```
