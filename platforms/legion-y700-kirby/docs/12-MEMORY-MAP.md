# Y700 — real memory map (from live FDT, 2026-12-06)

Source: `/home/silver/y700-restore/live-20261206-201053/fdt-root.bin`
(root read via Magisk), `/proc/iomem`, `/proc/cmdline`.

## DRAM ranges (device tree `/memory`)

| Range | Size |
|---|---|
| `0x00816e0000 – 0x0081a00000` | 3.1 MiB |
| `0x0081cf5000 – 0x0081d00000` | 44 KiB |
| `0x0081f20000 – 0x00824a0000` | 5.5 MiB |
| `0x00e1bb0000 – 0x00ff800000` | 476.3 MiB |
| `0x00ffe00000 – 0x0100000000` | 2 MiB |
| `0x0880000000 – 0x08af900000` | 761 MiB |
| `0x08b0000000 – 0x08ba300000` | 163 MiB |
| `0x08c0000000 – 0x0980000000` | **3 GiB** |
| `0x0980000000 – 0x0b00000000` | **6 GiB** |
| `0x0082800000 – 0x0084800000` | 32 MiB |
| `0x0084a00000 – 0x0086b00000` | 33 MiB |
| `0x00a1f80000 – 0x00a2000000` | 0.5 MiB |
| `0x00a2400000 – 0x00d4e23000` | 810.1 MiB |
| `0x00d5100000 – 0x00d8000000` | 47 MiB |

**There is no DRAM at `0x40000000`.** The QEMU loader window constant is
QEMU-only and must not be used on the device.

## Largest free (non-reserved) gaps

| Range | Size | Note |
|---|---|---|
| `0x0980000000 – 0x0b0000000` | 6 GiB | best candidate for the XNU high-memory window |
| `0x08c0000000 – 0x0980000000` | 3 GiB | second candidate |
| `0x00a2400000 – 0x00d4e23000` | 810 MiB | low bank, useful for loader/ADT payload |
| `0x00e1bb0000 – 0x00f3800000` | 284 MiB | low bank |

Reserved regions are the usual Qualcomm set: Gunyah hypervisor, XBL/AOP,
SMEM, ADSP/MPSS/CDSP, TZ, camera/video/cvp, splash, `ramoops@0xa2000000`.

## Consequences

1. **ADT**: describe a single high window, `base = 0x980000000`,
   `size = 0x180000000` (6 GiB). This matches the “6 GiB high-memory window”
   used by the piano macOS profile. Fallback: `0x8c0000000` + 3 GiB.
2. **Loader**: allocate through UEFI on the device, then place the kernel and
   ADT inside the chosen window; do not assume identity mapping of
   `0x40000000…0x70000000`.
3. **Early log**: `ramoops@0xa2000000` (4 MiB) exists in reserved-memory; a
   pstore/ramoops writer is a possible log channel if UART is unavailable.
4. **Panel**: cmdline says
   `msm_drm.dsi_display0=qcom,mdss_dsi_kirby_nt36523_csot_dsc_vid`
   → the **CSOT** panel variant, not BOE.

## Open questions

- Confirm which of the two 6 GiB halves is actually populated on the 12 GB
  SKU (FDT claims both 0x8c0000000+3 GiB and 0x980000000+6 GiB).
- Get the real UEFI memory map from the device (Mu-Silicium menu / UEFI shell)
  before wiring the loader window.
- Check whether `ramoops` is initialised by the bootloader or only by Linux.
