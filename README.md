# WerewolfOS

<p align="center">
  <img alt="License: MIT" src="https://img.shields.io/badge/license-MIT-334155?style=flat-square">
  <img alt="Kernel: Silver microkernel" src="https://img.shields.io/badge/kernel-Silver-475569?style=flat-square">
  <img alt="Architecture: AArch64" src="https://img.shields.io/badge/arch-AArch64-475569?style=flat-square">
  <img alt="Target: Android 16" src="https://img.shields.io/badge/target-Android%2016-3ddc84?style=flat-square&logo=android&logoColor=white">
  <img alt="Status: experimental" src="https://img.shields.io/badge/status-experimental-d97706?style=flat-square">
</p>

WerewolfOS is a distribution of the **crDroid Android 16 GSI** running on the
**Silver microkernel** through its Linux personality. The GSI supplies
`/system`, APEX payloads, ART and the Android runtime; Silver supplies the
kernel, Linux ABI, memory management, scheduler and drivers. Native Silver
console userspace is only a bring-up/test harness, not the product desktop.

The platform profiles are recorded in [`configs/werewolf-profiles.toml`](configs/werewolf-profiles.toml):

- **PC x86_64:** Alpine-style musl base, OpenRC, isolated glibc runtime, and
  KDE Plasma on Wayland. Limine is the target bootloader.
- **ARM64:** crDroid Android 16 GSI with Bionic, Android init/ART and the
  existing Silver Linux personality path.

The profiles share Silver's kernel and service boundary but use separate root
filesystem compositions. The PC profile keeps glibc under `/opt/glibc` so its
libraries do not leak into musl processes.

The kernel itself lives in a separate repository,
[`vvirei333/Silver-microkernel`](https://github.com/vvirei333/Silver-microkernel),
and is consumed here as a pinned submodule (`kernel/`). This repository never
vendors kernel sources.

## Layout

```
kernel/        git submodule → Silver-microkernel (pinned commit, kernel only)
os/            the distribution payload moved out of the kernel tree
  userspace/   EL0 services and apps (silverd, Howl, net, Android personality)
  third_party/ userland libraries (glib, Wayland, smoltcp, TLS)
  scripts/     image builders, GSI/boot-image tooling, QEMU/VM launchers
  assets/      demos and screenshots
  docs/        OS-level docs that are not in docs/ yet
  disk.img     clean base SFS image
bootloader/    silverboot: universal menu, payload container, USB log bridge
platforms/     board data: DTS/FDT dumps, manifests, boot-image builders
               ├─ redmi10c-fog/
               └─ legion-y700-kirby/   (active tablet path)
configs/       image/profile configurations
tools/         image assembly, packing, diagnostics
firmware/      board firmware notes and non-Apple blobs (never committed raw)
docs/          OS-level documentation
```

The Android host app is a separate repository,
[`vvirei333/SilverAPK`](https://github.com/vvirei333/SilverAPK): it is a
native, no-VM, no-root Silver runtime host inside the Android app sandbox
(`libskernel.so` + static Silver shell ELF). It is not vendored here.

## Build model

1. `git submodule update --init --recursive` → kernel at the pinned commit.
2. Build the kernel with the distribution userspace:
   `SILVER_USERSPACE_DIR=$PWD/os/userspace ./kernel/build_and_qemu.sh release --no-run`
   (or `os/scripts/dev.sh build qemu|detect|vm`). A sibling checkout is also
   found automatically by the kernel build script.
3. The platform builder (`platforms/<board>/...`) packs the kernel image plus
   the selected userspace payload into a RAM-only boot image.
4. The Android host APK (`SilverAPK`) boots it as a crosvm + Gunyah guest; no
   partition is touched. Fastboot is unusable on the tested units.

The kernel repository stays distribution-free: it never contains the EL0
userspace, bootloader, board images or OS scripts. Everything the kernel needs
at build time is passed in (`SILVER_USERSPACE_DIR`, link placement).

Kernel and OS are separate on purpose: the kernel has no board names, no
bootloader, no display menu. Everything device-specific is here.

## Status

- Kernel split: done; the kernel builds standalone and the submodule is pinned.
- Active OS path: **crDroid Android 16 GSI on Silver Linux personality**
  (see [docs/ANDROID-GSI.md](docs/ANDROID-GSI.md)). The GSI boot reaches
  `FinishBooting`, phase 1000 and user unlock under QEMU; the current blocker
  is Launcher3 HWUI/EGL surface bring-up (no first frame yet).
- APK host: separate [`SilverAPK`](https://github.com/vvirei333/SilverAPK)
  repository: native no-VM Silver runtime (seccomp bridge, low-VA static
  Silver ELF, no root).
- Platforms: Y700 FDT/hardware data collected; fog builder carried over.
- Fastboot is unusable on the tested units (USB reset/crashdump); the RAM-only
  VM path is the supported bring-up route.

## Rules

- Never flash from this repo; builders produce images only.
- A board manifest may name GPIOs and panel timings, never kernel addresses.
- The kernel ABI is versioned; a mismatch must fail closed.


---

> **Status 2026-12-08 (crosvm/Gunyah, Lenovo Y700).**
> virtio-blk is fixed for the `CNTFRQ_EL0 = 0` and `used.idx`-invisible cases
> (status-byte completion, fail-stop recovery). `WerewolfOS.img` boots to
> `WEREWOLF: starting Denial session...` and shows the kernel colour bars, but
> the first Denial frame is not reached yet: the init image load stalls and
> some boots take an EL1 abort at `exception_vectors+0x200`.
> See `docs/STATUS.md`, `docs/DENIAL.md`,
> `docs/denial-bringup-2026-12-08.md` and `docs/block-fix-2026-12-08.md`.
> Do not read the crosvm guest memfd (it hard-resets the tablet); one VM start
> per boot.

## Current Android userland (2026-12-11)

The OS userland is the **crDroid 12.12 Android 16 GSI**
(`crDroid-12.12-GSI_treble_arm64-ab-VANILLA-20260922`), an AOSP-derived
Android distribution running on the Silver microkernel Linux personality.
Details, image hashes, kernel/GSI status and the Launcher3 graphics blocker
are in [docs/ANDROID-GSI.md](docs/ANDROID-GSI.md).

License scope and third-party notice locations for the GSI and Linux ABI are
documented in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
