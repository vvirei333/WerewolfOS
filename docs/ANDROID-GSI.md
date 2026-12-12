# Android 16 userland: the crDroid GSI

**Honest status: the Android userland in the current bring-up is not built by
WerewolfOS.** It is the crDroid 12.12 Generic System Image (GSI), an
AOSP-derived Android 16 userspace. The Silver microkernel remains ours; the
GSI supplies `/system`, the APEX payloads and the Android runtime.

This document records exactly what the image is, where it came from, how it is
being fitted to the kernel, and what still does not work.

## Source and identity

| Field | Value |
|---|---|
| File | `crDroid-12.12-GSI_treble_arm64-ab-VANILLA-20260922.img.xz` |
| SHA-256 (xz) | `b0797c0c93b7fbfbae4cec0e7440fd6f0527abbbc891cc57ac186445d5ef5871` |
| Decompressed | `crDroid-a16.img`, 2,934,730,752 bytes |
| SHA-256 (img) | `5595851f2f6a1f341000d085276bbe28ca584f25ab04236270ece828c27005d0` |
| Filesystem | ext4, system-as-root |
| Android | 16 (SDK 36.1) |
| Build | `BP4A.251205.006`, `ro.build.type=user`, `ro.build.tags=release-keys` |
| Product | `generic` / `mainline`, arm64 A/B, VANILLA (no GApps) |

The image is a **user** build (`ro.debuggable=0`). Its ART is therefore the
userfaultfd configuration, not the read-barrier configuration used by a
userdebug device build. That single fact decides the integration strategy
below.

## What the image contains

`debugfs`/7-Zip inspection of the decompressed image:

- `system/` — the full Android platform: `bin/`, `lib64/`, `etc/`, `framework/`,
  `usr/`, `product/`, `system_ext/`, `build.prop`.
- `apex/` — the APEX packages (`.apex`/`.capex`) for ART, i18n, runtime,
  tzdata, adbd, adservices, and the rest of the boot class path.
- `bootstrap-apex/`, `linkerconfig/` (empty in the image; namespace config is
  generated at first boot), `etc/`, `vendor/`, `odm/`.
- No prebuilt `boot.art`/`boot.oat`: a GSI compiles its boot image on first
  boot (`odrefresh`/`dex2oat`) into `/data`.

The useful parts for the Y700 bring-up are the **complete Android 16 closure**:
framework jars, `lib64` (including `libandroid.so`, `libicu*`,
`libnativehelper`), `public.libraries.txt`, linker config, ICU data and
tzdata. Those are what a hand-assembled image kept missing.

## Integration strategy (current)

1. The GSI is decompressed on the host; the tree is treated as a **donor**.
2. The kernel keeps the **device ART** (Lenovo Y700 userdebug build,
   read-barrier / `concurrent-copying=true`) and its boot image patched to
   match. This avoids `userfaultfd`, which the kernel does not implement yet.
3. Missing platform pieces are copied from the GSI or from the device APEXes
   into the SFS image at the paths the runtime actually resolves. SFS is
   mounted at `/sfs`, `/system` and `/apex` from the **same image root**, so a
   guest path `/apex/com.android.i18n/lib64/libicu_jni.so` is stored as
   `com.android.i18n/lib64/libicu_jni.so` inside the image (the `apex/`
   directory inside the image is `/system/apex`, not `/apex`).
4. The boot image is multi-image: the primary `boot.oat` and every component
   `boot-*.oat` must carry the same `concurrent-copying` value. The image ships
   `concurrent-copying=false`; all components are patched to `true` and the
   OAT key-value-store size is decremented accordingly.
5. A linker namespace config is installed at `/system/etc/ld.config.arm64.txt`
   (the image's generated `/linkerconfig` does not exist). It is the device
   config, with the ART namespace made non-isolated so the JNI closure can be
   resolved while the SFS layout is still being completed.

## Host stand (QEMU) versus the tablet

The kernel now boots the same SFS image in QEMU `virt` (single vCPU) to the
Howl prompt. The QEMU path had never received a timer interrupt:
`driver_resources::gic_bases()` returned `None` for the `Qemu` platform, so
`gic::init()` bailed out and the old `TIMER TEST` line only measured
`CNTPCT`. The QEMU GICv2 bases (`0x0800_0000` / `0x0801_0000`) are now bound
when the tree does not describe a controller, and the idle task receives the
periodic tick.

With that fixed, `app_process64 --zygote` in QEMU reaches the dynamic linker.
Its first stop was `RETAA` (a signed return): QEMU `cortex-a72` has no
FEAT_PAuth. The kernel now emulates `RETAA`/`RETAB` as the plain `RET` they
wrap, which is the standard way to run PAC-instrumented binaries on non-PAC
hardware. The linker then gets as far as bionic's locale/global
initialisation and faults on `ldr x0, [x0, #2568]` with `x0 == 0`; that is a
bionic initialisation issue, not PAC. The same image on the tablet reaches
`ZygoteInit`. The host stand is therefore usable for kernel and early-userland
work, while the tablet remains the reference for the ART/JNI path.

## Bring-up state (2026-12-11)

Verified on `adb -s HA2C7R5Q` with crosvm/Gunyah, 2 vCPUs:

- The kernel boots the SFS image, mounts `/system` and `/apex`, and starts
  `app_process64 --zygote`.
- ART loads the patched multi-image boot image, prints
  `START com.android.internal.os.ZygoteInit uid 0`, initialises the
  generational CC collector, the APEX namespaces and the i18n APEX.
- `libicu_jni.so` loads successfully, including `icudt76l.dat` and the tzdata
  directory.
- The full early JNI closure loads: `libicu_jni.so`, `libjavacore.so`,
  `libopenjdk.so` (with `icudt76l.dat`, tzdata and the statsd libraries).
- The kernel now exports real `AT_HWCAP`/`AT_HWCAP2` from the ID registers,
  so ART no longer logs the `-a53,-crc,-lse,-fp16,-dotprod` mismatch.
- Unrepairable EL0 faults are delivered as SIGSEGV with a proper siginfo
  (`SEGV_MAPERR`/`SEGV_ACCERR`, `si_addr`), and `futex` requeue succeeds.
- Signal dispositions are inherited across fork/clone (process state in
  Linux) and `rt_tgsigqueueinfo` is accepted, so the forked zygote task runs
  ART's handler instead of dying with bionic's resend error.
- Current stop: a **genuine null read** in AOT/native code. ART's handler now
  runs and re-raises, so the process exits with the expected status 139. The
  next task is identifying that null (tombstone or a kernel-side fault-PC
  record); the signal plumbing itself is no longer the blocker.
- Also open: `membarrier` still reports `ENOMEM/ENOSYS` to ART's fault handler
  (non-fatal at this point), and a process abort can still end in an EL1
  exception in the kernel teardown path.

There is **no Android desktop** yet: zygote, the property service, logd,
`/dev/socket`, SELinux stubs and `system_server` are still ahead.

## Why not use the GSI's ART directly

The GSI's `libart.so` is a user build. Its GC path is `gUseUserfaultfd`, which
needs `userfaultfd(2)` (and the `UFFDIO_*` ioctls) in the kernel. The Silver
kernel does not implement it yet. Swapping to the GSI ART would replace the
current "staged JNI closure" problem with a kernel feature gap.

The planned order is therefore:

1. finish the native JNI closure with the device ART (current step);
2. reach a stable zygote and the property/socket services;
3. implement `userfaultfd` (or generate a read-barrier boot image in-guest);
4. only then consider moving to a GSI-native ART.

## Licensing and attribution

The GSI is crDroid, built from AOSP sources. It is **not** covered by the
WerewolfOS/Silver licence. AOSP components are Apache-2.0; crDroid additions
carry their own licences. The image is used locally for bring-up and is not
redistributed by this repository. Do not commit the 2.9 GB image or its
decompressed tree; keep only hashes, scripts and notes here.
