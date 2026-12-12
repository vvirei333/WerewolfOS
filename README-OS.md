# WerewolfOS — OS repository

The distribution lives in [README.md](README.md). Kernel sources are the
[`Silver-microkernel`](https://github.com/vvirei333/Silver-microkernel)
submodule at `kernel/`; the Android host app is the separate
[`SilverAPK`](https://github.com/vvirei333/SilverAPK) repository.

See [docs/README.md](docs/README.md) for the documentation index. The EL0
userspace, bootloader, board data and image tooling live under `os/`; the
kernel submodule is kernel-only.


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

The Android 16 userland used for the Y700 bring-up is the **crDroid 12.12
GSI** (`crDroid-12.12-GSI_treble_arm64-ab-VANILLA-20260922`), an AOSP-derived
image. It is **not** a WerewolfOS build: the Silver microkernel is ours, the
Android userspace is borrowed for bring-up. The image is a user build
(SDK 36.1, `BP4A.251205.006`), so its ART uses userfaultfd; the kernel
currently keeps the tablet's userdebug ART instead. Details, hashes, the SFS
path rules and the exact zygote state are in
[docs/ANDROID-GSI.md](docs/ANDROID-GSI.md).
