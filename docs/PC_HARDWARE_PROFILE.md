# PC hardware profile

Captured read-only on 2026-12-26 from the development PC. This document
contains hardware identifiers needed for the x86_64 bring-up. Storage serials,
MAC addresses and partition UUIDs are intentionally omitted.

## Platform

| Item | Value |
|---|---|
| Architecture | x86_64 |
| CPU | AMD Ryzen 5 PRO 3600, family 23, model 113 |
| Cores / threads | 6 / 12 |
| Virtualization | AMD-V, SVM |
| Physical address bits | 43 |
| Virtual address bits | 48 |
| RAM | 16 GiB |
| Mainboard | Gigabyte B450M H |
| BIOS | American Megatrends International, F68a, 2026-04-14 |
| IOMMU | AMD Starship/Matisse, PCI ID `1022:1481` |
| Boot mode | UEFI |
| Current boot entry | Limine on the NVMe EFI partition |

## PCI devices

| BDF | Device | PCI ID | IRQ | Driver needed in Linux personality |
|---|---|---|---:|---|
| `01:00.0` | Patriot P300 NVMe controller, MAP1202 | `1e4b:1202` | 61 | NVMe block |
| `02:00.0` | AMD/ASMedia USB 3.1 xHCI | `1022:43d5` | 42 | xHCI USB host |
| `02:00.1` | AMD/ASMedia SATA controller | `1022:43c8` | 41 | AHCI/SATA |
| `09:00.0` | Realtek RTL8111/8168/8211/8411 | `10ec:8168` rev 16 | 24 | Realtek Ethernet |
| `0a:00.0` | NVIDIA GeForce GTX 1650, TU116 | `10de:2188` rev a1 | 81 | DRM/KMS + NVIDIA GPU module |
| `0a:00.1` | NVIDIA TU116 HD Audio | `10de:1aeb` | 77 | HDA audio |
| `0a:00.2` | NVIDIA TU116 USB 3.1 | `10de:1aec` | 51 | xHCI USB host |
| `0a:00.3` | NVIDIA TU116 USB Type-C/UCSI | `10de:1aed` | — | USB-C/UCSI |
| `0c:00.1` | AMD PSP cryptographic coprocessor | `1022:1486` | — | optional security service |
| `0c:00.3` | AMD Matisse USB 3.0 | `1022:149c` | 52 | xHCI USB host |
| `0c:00.4` | AMD Matisse HD Audio | `1022:1487` | 79 | HDA audio |
| `00:14.0` | AMD FCH SMBus | `1022:790b` | — | SMBus service |
| `00:14.3` | AMD FCH LPC bridge | `1022:790e` | — | platform service |

The PCI root complex, bridges and AMD data fabric are omitted from the table
above as topology records. The kernel must still enumerate and preserve them.

## Important BARs

These are the currently assigned physical resources and are useful for the
first PCI broker tests. They are not a substitute for reading BARs from the
device configuration space at boot.

### NVIDIA GTX 1650 (`0a:00.0`)

| BAR | Range | Type |
|---|---|---|
| BAR0 | `0xfb000000..0xfbffffff` | MMIO, 16 MiB |
| BAR1 | `0xd0000000..0xdfffffff` | prefetchable MMIO, 256 MiB |
| BAR3 | `0xe0000000..0xe1ffffff` | prefetchable MMIO, 32 MiB |
| BAR5 | `0x0000e000..0x0000e07f` | I/O, 128 bytes |
| extra | `0xfc000000..0xfc07ffff` | MMIO, 512 KiB |

### NVMe (`01:00.0`)

| BAR | Range | Type |
|---|---|---|
| BAR0 | `0xfc700000..0xfc703fff` | MMIO, 16 KiB |

### Realtek Ethernet (`09:00.0`)

| BAR | Range | Type |
|---|---|---|
| BAR0 | `0x0000f000..0x0000f0ff` | I/O, 256 bytes |
| BAR2 | `0xfc504000..0xfc504fff` | MMIO, 4 KiB |
| BAR4 | `0xfc500000..0xfc503fff` | MMIO, 16 KiB |

## IOMMU groups

The groups relevant to device ownership are:

- Group 14: NVMe alone.
- Group 15: chipset USB, SATA, bridges and Realtek Ethernet together.
- Group 16: the complete NVIDIA function group (`0a:00.0` through `.3`).
- Group 20: AMD USB controller alone.
- Group 21: AMD HD Audio alone.

The Linux personality must request a whole IOMMU group for DMA-capable device
services. It must not hand out the NVIDIA display function without its audio,
USB and UCSI functions, and it must treat the chipset group as a shared group.

## Storage layout observed

| Device | Size | Partitioning / filesystem |
|---|---:|---|
| NVMe Patriot P300 | 476.9 GiB | EFI, Microsoft reserved, EFI, recovery, NTFS, `/boot` FAT, root Btrfs |
| WDC WD10EZEX SATA | 931.5 GiB | two EFI partitions and one large NTFS partition |

The active Linux root is on the NVMe Btrfs partition. The SATA disk is mounted
as the project volume. The first SFS1 integration should use a dedicated QEMU
disk image and a virtual block device; it must not rewrite either physical disk.

## Bring-up order for this machine

1. Limine handoff: memory map, HHDM, GOP and ACPI RSDP.
2. PCI configuration-space enumeration and BAR sizing.
3. AMD IOMMU discovery and a minimal DMA domain service.
4. NVMe read-only block service, then SFS1 mount in the Linux personality.
5. Realtek Ethernet service.
6. xHCI/USB service and input devices.
7. HDA audio service.
8. GOP-backed DRM/KMS compatibility path.
9. NVIDIA TU116 module and accelerated DRM path.
10. Wayland, Mesa and KDE Plasma userspace.

The first real-machine boot remains a later step. All driver work is developed
and tested in QEMU first with the same Linux-personality interfaces.
