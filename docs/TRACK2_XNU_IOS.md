# Track 2 — XNU, iOS and iPadOS on the VM

Status: research / planning (2026-12-07). This track is independent of the
Silver microkernel bring-up. It answers one question: what can actually run
inside the Android-hosted crosvm + Gunyah VM, and what cannot.

Short answer:

- **XNU + a Darwin userland is feasible** and is being done by others on
  ARM64 `virt` platforms (PureDarwin boots XNU to a shell on QEMU `virt`).
  Our Gunyah guest already provides the required pieces: EL1, GICv3, generic
  timer, PL011/16550 console and shared RAM.
- **Stock iOS / iPadOS is not feasible on this path.** It needs Apple's
  iBoot, SEP firmware, device-specific hardware models and Apple's closed
  userland. Corellium does it with a custom type-1 hypervisor plus SEP/iBoot
  models and licensed firmware; that is a different product, not an APK.
- The realistic second product is **Darwin-on-WerewolfOS**: XNU plus an open
  userland (PureDarwin or our own), with iOS *research* limited to kernels and
  ramdisks we are legally allowed to handle.

## 1. What is open and what is not

| Layer | Source | Can we ship it? |
|---|---|---|
| XNU kernel | Apple open source (APSL) | yes, build and modify |
| Large parts of Darwin userland | Apple open source / PureDarwin | yes, with license notices |
| launchd / XPC / frameworks | partly open, partly rewritten (PureDarwin) | yes for the open parts |
| iBoot, SEP firmware, iDevice drivers | closed, per-device | no |
| iOS / iPadOS system image, SpringBoard, App Store apps | closed | no redistribution |
| Apple device tree / kexts for iPhone hardware | closed | no |

Consequence: we can boot **XNU as a kernel** and a **Darwin userland**, but we
cannot turn an Android tablet into an iPhone. Anything that requires iBoot or
SEP (activation, Secure Enclave keys, Face ID, cellular baseband, App Store)
stays out of scope.

## 2. Prior art (what to reuse)

| Project | What it proves | Use for us |
|---|---|---|
| [PureDarwin arm64 virt](https://puredarwin.org/handbook/targets/arm64-virt.html) | XNU boots to a shell on QEMU `virt`: GICv3, 16K pages, virtio, ramfb, xHCI, ext4 root | **primary base**; same virtual hardware shape as crosvm |
| [alephsecurity/xnu-qemu-arm64](https://github.com/alephsecurity/xnu-qemu-arm64) | iOS 12.1 kernel + ramdisk to bash, kernel patching, GDB scripts, KVM | kernel-debug technique only; patched iOS image is not redistributable |
| [samhenrigold/qemu-ios](https://github.com/samhenrigold/qemu-ios) | legacy iPhone/iPod/iPad 1 firmware to SpringBoard, GL, networking | reference for device models; firmware still Apple's |
| [TrungNguyen1909/qemu-t8030](https://github.com/TrungNguyen1909/qemu-t8030), [eShard](https://www.eshard.com/blog/emulating-ios-14-with-qemu) | iOS 14 boot, restore, UIKit window | shows the size of the device-model effort |
| [Corellium](https://www.corellium.com/platform) | commercial ARM type-1 hypervisor, SEP/iBoot models, root by construction | proves iOS virtualization needs a product-scale hypervisor and firmware licensing |
| [Inferno](https://github.com/ChefKissInc) | iPhone 11 / iOS 14 emulation | reference |
| [UniXNU](https://unixnu.com/porting/platform) | XNU platform porting notes (ADT, ArmCpu, GIC, SMMU) | porting guide |

The XNU tree already contains an **Apple Virtualization.framework guest**
platform (`pexpert/arm64/VMAPPLE.h`): GICv3, PL011, 16K pages,
paravirtualized PAC/CTRR. That is the closest existing platform to a
crosvm/Gunyah guest and the best starting point for a port.

## 3. What our VM already gives XNU

| Requirement | Gunyah guest today | Note |
|---|---|---|
| EL1 execution | yes | crosvm enters the payload at EL1 |
| GICv3 + redistributors | yes | FDT reports `gic3=1`, dist `0x08000000`, CPU `0x08010000` |
| Generic timer, PPI 30 | yes | already used by Silver |
| Console | PL011 (`hardware=sbsa`) or NS16550A (`hardware=serial`) | XNU VMAPPLE uses PL011 |
| RAM | 512 MB–1 GB shared window | XNU wants 2–4 GB; 1 GB is workable for a shell |
| Block device | virtio-blk / EDK2 + virtio | XNU needs a driver; PureDarwin has virtio |
| Network | virtio-net | later |
| Entropy | virtio-rng | XNU boot may block without it |
| Page size | guest 16K over 4K stage-2 | supported; PureDarwin proves the 16K kernel |
| CPU features | real SM8650 cores (ARMv9, PAC/BTI) | Gunyah does not fake a CPU model |
| SMP | XNU supports; our runner uses `--cpus 1` | start single-core |

Gaps to close: a boot loader/kernel-collection handoff that crosvm can start,
virtio drivers in the kernel collection, entropy, and a root filesystem
(ext4 or a ramdisk).

## 4. Two implementation routes

### Route A — PureDarwin arm64 image as the guest (recommended first)

1. Build the PureDarwin `image-arm64-virt` (16K XNU + loader + ext4 root) on
   the host.
2. Boot it under crosvm + Gunyah with `-M virt`-equivalent devices: PL011
   console, GICv3, virtio-blk for the root image, 1 GB RAM, one vCPU.
3. Start with `--serial type=file,...` (never share crosvm's stdout), exactly
   like the Silver runner.
4. Acceptance: XNU prints its version banner and reaches a shell on the serial
   line; then mount ext4, then DHCP over virtio-net.

This route is mostly integration: our VM already looks like QEMU `virt`
(which PureDarwin supports), and no Apple firmware is involved.

### Route B — custom XNU platform (`VMAPPLE`-derived)

Only if Route A's loader cannot be made to work under crosvm:

1. Take XNU `main`, keep the VMAPPLE platform expert, adjust the ADT/device
   tree contract to the crosvm-generated FDT.
2. Add virtio-blk/net/rng kexts (PureDarwin already has virtio).
3. Build a kernel collection and a minimal ramdisk; load via a small loader or
   EDK2 + `BOOTAA64.EFI`.
4. Acceptance: same as Route A, then SMP.

Route B is a multi-week kernel port; Route A is the correct first experiment.

## 5. Why iOS / iPadOS cannot follow the same road

- **iBoot and SEP are closed and device-bound.** iOS boots through iBoot,
  which verifies IMG4 signatures and loads SEP firmware. Neither is
  redistributable, and SEP keys are fused per device.
- **Peripherals are custom.** Corellium models AIC, DART, ANS2, display, ISP,
  ANE and SEP at register level; that is years of reverse engineering and a
  type-1 hypervisor with firmware loading.
- **Legal.** Shipping or downloading iOS images is not permitted; even
  research use needs firmware the user already owns and a legal theory.
- **Hardware support.** There is no SEP, no Apple display controller, no
  Apple storage controller on a Lenovo tablet.

Therefore "iOS in a VM on the Y700" is limited to:
- booting an XNU kernel with a ramdisk for research (no UI, no SEP), or
- running a Darwin userland (Route A), or
- remote/cloud iOS virtualization (Corellium-style), which is not this APK.

**iPadOS** is the same iOS stack with a different userland/UI; it inherits
every blocker above. "ipaOS" in the plan is treated as iPadOS.

## 6. What "OneiOS / xnuhost" should mean

The old APK note ("OneiOS xnuhost as a Linux process, no Gunyah") cannot run
XNU itself: XNU is an EL1 kernel and needs the MMU, GIC and timer. A hosted
process can only be one of:

1. **Darwin userland on Linux** — a compatibility layer for Mach-O/Darwin
   binaries (huge, and not XNU).
2. **A userspace emulator** (QEMU user-mode style) for individual Darwin
   binaries — slow, no kernel.
3. **A VM** (this track) — the only route that runs real XNU.

Recommendation: rename the track to **Darwin-on-WerewolfOS** and treat
"OneiOS" as the product name for the VM image, not as a hosted process.

## 7. Milestones

| # | Milestone | Acceptance |
|---|---|---|
| D0 | PureDarwin image boots in QEMU on the host | shell prompt, 16K XNU banner |
| D1 | Same image boots under crosvm+Gunyah on the Y700 | banner + shell in `serial.log`, no crashdump |
| D2 | Block + root filesystem | ext4 root mounts, `ls /` works |
| D3 | Network | DHCP lease over virtio-net |
| D4 | Display/input bridge | framebuffer in a Surface (reuse Denial work) |
| D5 | Custom XNU platform (if needed) | kernel collection built from our tree |
| D6 | Research image (optional) | XNU + ramdisk only, no Apple userland |

Each milestone needs a saved serial log; a claim without a log is not a
milestone.

## 8. Immediate next actions

1. Fetch/build PureDarwin `image-arm64-virt` and boot it in host QEMU to
   confirm the image and capture the expected serial output (D0).
2. Add a "Darwin" payload to the APK boot menu pointing at that image and a
   crosvm profile with PL011 + virtio-blk (D1).
3. Keep the Apple-firmware question out of the repository: no iOS images, no
   IPSW, no SEP blobs.
4. Record all findings in this file and in `platforms/legion-y700-kirby/docs/`.

## Sources

- PureDarwin arm64 virt: https://puredarwin.org/handbook/targets/arm64-virt.html
- PureDarwin status/targets: https://puredarwin.org/handbook/status.html
- XNU VMAPPLE platform: https://github.com/apple/darwin-xnu/blob/main/pexpert/pexpert/arm64/VMAPPLE.h
- alephsecurity iOS on QEMU: https://github.com/alephsecurity/xnu-qemu-arm64
- qemu-ios (legacy devices): https://github.com/samhenrigold/qemu-ios
- eShard iOS 14 emulation: https://www.eshard.com/blog/emulating-ios-14-with-qemu
- Corellium platform and SEP model: https://www.corellium.com/platform
- UniXNU platform porting: https://unixnu.com/porting/platform
