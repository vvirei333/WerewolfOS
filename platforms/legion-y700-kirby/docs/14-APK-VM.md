# Silver in an APK — VM path on the Y700 (2026-12-07)

Goal: install one APK on the Y700, press Start, and boot a second OS without
fastboot, without flashing, and without losing Android. The same shell should
later host OneiOS (hosted XNU) as a second payload.

## What the device actually offers

Measured on the unit (TB321FU, SM8650, Android 16, kernel 6.1.124):

| Item | Result |
|---|---|
| `/dev/kvm` | absent; `/sys/module/kvm` is loaded but exposes **no misc device** (pKVM for AVF only) |
| `/dev/gunyah` | present, world rw; `gunyah_loader`, `gh_rm_drv`, `gh_dbl`, `gunyah_qcom`, `hvc_gunyah` loaded |
| `ro.boot.hypervisor.protected_vm.supported` | `true` |
| `/dev/kgsl-3d0` | present |
| `/dev/udmabuf` | **absent** (no module) |
| `/dev/dma_heap/qcom,system` | present |
| DRM | `card0`, `renderD128` |
| Backlight / battery | `panel0-backlight`, `battery` |
| crosvm | `/apex/com.android.virt/bin/crosvm` (AVF; x86-KVM-oriented help) |

DroidVM (`cn.classfun.droidvm`) proves that **crosvm + Gunyah works on this
SoC**: its `vms.json` has `backend:"crosvm"`, `hypervisor:"gunyah"`,
`hugepages:true`, `prepare_lend_mthp:"single"`,
`protected_vm:"pseudo_unprotected"`, and its `gunyah.json` explicitly lists
SM8650 with `mthp_single`. It ships its own 17.5 MB crosvm
(`/data/data/cn.classfun.droidvm/usr/bin/crosvm`) with Gunyah, EDK2 firmware
(`edk2-gunyah.fd`), virtio-PCI, `--android-display-service`, and it has booted
an Alpine guest (console logs in `cache/console_*`).

A raw crosvm invocation from `su` **without** DroidVM's domain, hugepage
preparation and flags produced a Qualcomm crashdump. That is the lesson: the
APK must run the VM through a properly prepared, privileged helper, never a
bare shell command.

## Architecture

```
Silver shell APK (Kotlin/Rust UI)
 ├─ RootService (foreground, Magisk su)
 │    ├─ extract assets: kernel Image, guest DTB, SFS disk
 │    ├─ prepare memory: 2 MiB hugepages / mTHP (single-parcel, SM8650)
 │    ├─ start crosvm --hypervisor gunyah --protected-vm-pseudo-unprotected
 │    │     --hugepages --prepare-lend-mthp-mode single
 │    │     --serial type=stdout (logcat) / --android-display-service
 │    └─ stop / restore Android (stop VM, restore display, wakelock off)
 ├─ UI: Start/Stop, serial console, later a Surface with the guest frames
 └─ assets: kernel + DTB + disk (disk can be downloaded on first run)
```

The guest is a normal arm64 Image; crosvm generates the guest FDT (or takes a
DTB). The guest devices are virtio-PCI: block (SFS), input (evdev), GPU
(display), serial.

## Two payloads, one shell

| Payload | Mechanism | Needs Gunyah? | Notes |
|---|---|---|---|
| **Silver OS** | Silver guest under crosvm + Gunyah | yes | our microkernel + Denial; console first |
| **OneiOS** | hosted XNU (`xnuhost`) as a Linux process | **no** | Treble backend + host profile; safer and faster to a visible iOS |

OneiOS's hosted path does not need a hypervisor, so it can be integrated as a
second payload in the same APK without the Gunyah risks.

## Phases

| Phase | Deliverable | Acceptance |
|---|---|---|
| A0 | Read-only FDT dump from crosvm (`--dump-device-tree-blob`, **without** Gunyah) | host has a parsable DTB with RAM/UART/GIC/PCI addresses |
| A1 | Linux control guest through crosvm+Gunyah (DroidVM's exact flags) | serial console from the VM in logcat |
| A2 | Silver console guest | `SILVER ... howl>` in logcat |
| A3 | APK shell | Start/Stop, asset extraction, serial console in the app |
| A4 | Block/SFS | Silver mounts the image, `ls /sfs` works |
| A5 | Display/input | guest frames in a Surface; touch via `--multi-touch` |
| A6 | Denial | compositor frame on the panel from the VM |
| B0 | OneiOS Treble probe on Y700 | host profile + `bridgectl treble`-style inventory |
| B1 | hosted XNU on Y700 | `xnuhost` boots, display + touch |

## Open questions

- Does crosvm's generated DTB describe a PL011/SBSA UART that Silver's tree
  binding understands? Dump it first.
- crosvm's guest RAM base/load offset and PCI ECAM: Silver's `crosvm` profile
  must match them exactly.
- Hugepage preparation outside DroidVM: can the APK do the same mTHP/LEND
  sequence, or does it need a small native helper (the DroidVM daemon is the
  reference)?
- SELinux: the app domain must be allowed to open `/dev/gunyah`; `su` alone is
  not enough and can crashdump.
- `/dev/udmabuf` is missing, so OneiOS's KGSL 3D may need a dma-buf fallback.

No partition is written by any of this. Android remains the host.

## Live results (2026-12-07, TB321FU)

The APK now starts crosvm under Gunyah from its own root service and the
Linux control guest boots to userspace. Two host prerequisites were found the
hard way; both are load-time only and vanish on reboot:

1. **`/dev/gunyah_share`** is required. Without it crosvm logs
   `GH_VM_SET_BOOT_CONTEXT failed` (benign on this 6.1 kernel) and then dies
   with `failed to initialize virtual machine: No such file or directory`.
   Load DroidVM's modules (kernel 6.1 = `android14-6.1`):
   `gunyah-kvcalloc-gki-6.1.ko` then `gunyah-host-share-gki-6.1.ko`.
   The runner looks for `modules/*.ko` under `SILVER_DIR` and insmods them.
2. **`ulimit -l unlimited`** and **`DROIDVM_SHIM_PARCEL_MB=512`**. Gunyah
   accounts lent memory against `RLIMIT_MEMLOCK`, and a 1 GiB window is safer
   split into parcels. The runner sets both.

Observed boot chain for a working guest:

```
GH_VM_SET_BOOT_CONTEXT failed        (expected, 6.1 has no 0x0a ioctl)
GUNYAH-SHARE-BLOB: gpa=0x80600000 ...
SHIM: accepted / memory now ...
GH-SHIM: handing over to the payload
[    0.000000] Booting Linux on physical CPU ...
```

The Linux guest (DroidVM's `vmlinuz` + `initramfs.img`) prints over
`--serial type=stdout,hardware=serial` and reaches the initramfs shell, which
proves the runner, the memory share, and the serial path.

Silver's own Image still prints nothing on either `hardware=serial`
(ns16550a) or `hardware=sbsa`. The tree binder only matched `arm,pl011`;
crosvm's SBSA node uses `arm,sbsa-uart`, so that compatible string was added
to `kernel/platform/fdt.rs`. Whether the kernel then reaches its console is
the next single test.

### Safety

A 1024 MB guest plus repeated starts ended in an abrupt power-off. Keep the
APK default at **512 MB**, load `/dev/gunyah_share` first, and do not retry a
failed Gunyah start in a loop: stale memparcels and memory pressure are what
the device punishes. `bootreason` after recovery was plain `reboot`, and all
partitions remained stock.

## Host-provided device profile and driver inventory (APK)

The APK now collects, after an explicit first-launch consent, a local profile
that is the host→guest contract for the kernel and OS (and later XNU):

- props: product, board, SoC, ABI, EGL/Vulkan backend (no SKU, IMEI, serial or
  account identifiers)
- `uname`, `/proc/version`, `/proc/cmdline`, CPU and memory info
- `/proc/interrupts`, `/proc/partitions`, `/proc/devices`, mounts
- PCI inventory (vendor/device/class), platform devices, DRM/graphics/input/
  net/thermal/dma-heap/IOMMU classes, loaded modules
- GPU: kgsl `gpu_model`, clock and available frequencies, `/vendor/lib64/egl`,
  Vulkan HAL presence
- a copy of the live FDT (`/sys/firmware/fdt`) as `device-tree.dtb`

It is written to `Android/data/dev.silver.shell/files/device/profile.json`
(+ `device-tree.dtb`), can be shared as JSON, and can be **deleted** from the
same card. Deleting removes both files and forgets consent, so the warning is
shown again before the next collection.

The GPU card detects the Adreno model (`Adreno750v2` here, `egl=adreno`,
`vulkan=adreno`) and stages a verified `gpu.json` pack under `files/gpu/` for
the future crosvm `--gpu` wiring. No pack is published yet; the card reports
`Failed: HTTP 404` and stages nothing.

This replaces hardcoding one board: the profile is the data the kernel, the
OS and the hosted XNU track consume, while the APK stays device-agnostic.

## Silver kernel under Gunyah: first real boot (2026-12-07)

The microkernel now executes inside a crosvm+Gunyah VM and reaches
`kernel_main`. The decisive discoveries:

1. **Link address must be the payload address.** crosvm's shim loads the
   payload at `0x80600000`; a kirby image linked for `0xa8010000` takes the
   `.Lfog_park` path silently. Build with
   `SILVER_LINK_PA=0x80600000`.
2. **`__dram_base` must stay `0x80000000`.** The boot MMU builds an identity
   window `[__dram_base, +1 GiB)`. Building with `0x80600000` makes the
   post-MMU code fetch the wrong PA and hang. Guest RAM really starts at
   `0x80600000` (crosvm `/memory`), but that belongs to the allocator window
   from the FDT, not to the identity map base.
3. **The shim passes a valid FDT in `x0`.** Here it is at `0x80200000`
   (`totalsize` ~0x1f1a). The kernel's boot record confirms
   `dtb=0x80200000 el=4`, and a direct byte peek reads `0xd0`.
4. **`fog::probe` rejected the non-Qualcomm root compatible.** A `crosvm`
   build now accepts the live tree as a generic virt machine and still takes
   memory/UART/GICv3 from it. Observed: `mem=0x8092f000..0xa0000000`,
   `gic3=1`, `uart=0x3f8`, `kind=Ns16550`.
5. **Console.** crosvm with `--serial hardware=serial` creates an NS16550A at
   `0x3f8`; a 16550 driver was added. Its FDT also advertises a PL011 at
   `0x9000000` that this configuration does not map, so the console must use
   the probe's UART node (`crosvm` build does). Entry markers `A`..`I` are
   emitted to `0x3f8` so no boot failure is silent.
6. **QEMU fallbacks are wrong here.** The forced virt identity made RTC probe
   the PL031 at `0x9010000` and the panel paint the SM6225 framebuffer; both
   are now disabled in the `crosvm` build.

### Remaining blocker

Reading the FDT at `0x80200000` is flaky: some boots parse it fully
(`fog valid=1`), others hang after the first byte peek. The address sits in
the shim's 6 MiB region, outside the shared RAM window. Next options, in
order: copy the DTB into the payload's RAM window from the shim path, have
crosvm place it in `/memory`, or seed the crosvm profile from the boot record
(image end, RAM size, GIC bases) and use the live tree only when readable.

After that: virtio-pci enumeration (ECAM/ITS), virtio-blk SFS, then display
and input, which is what "host emulation" needs from this kernel.

### Bring-up fixes after the first console (2026-12-07, later)

- **Serial must not share crosvm's stdout.** With `--serial type=stdout` the
  guest stops in the middle of a line at random points while crosvm keeps
  running: the vCPU blocks in the UART MMIO path next to the host logger.
  DroidVM writes serial to its own file, and the runner now does the same
  (`type=file,path=$SILVER_DIR/serial.log,console`) and tails it into the app.
- **The live DTB is copied into RAM.** crosvm places it at `0x80200000`,
  outside `/memory`; repeated reads (`driver_resources`, RTC, SFS) can fault.
  `fog::probe` copies it once into `.bss` and `dtb_slice` serves the copy.
- **QEMU ECAM is not mapped by Gunyah.** The first deep boot reached heap init
  and then aborted in `sfs::load()` at `FAR=0xffff004010000000` — QEMU's
  `0x4010000000` ECAM window. The `crosvm` build no longer probes PCI ECAM or
  `sdhci_base()`; a diskless console needs neither.
- **Single vCPU.** The kernel is single-core on this path, so the runner uses
  `--cpus 1`; the second vCPU was never brought up and only added variance.

Best observed boot: `SILVER MMU OK` → `CACHE=ON` → `heap ready base=0x8093f000
test_value=42`. Some boots still stop earlier for reasons not yet isolated;
the next step needs a guest debugger (`--gdb`) or crosvm tracing rather than
more blind runs.

### Debug channel limits (same day)

- The boot log is correct but **very slow**: the emulated 16550 drains at
  roughly 15–60 bytes/s, so a full boot needs 1–3 minutes. PTY output blocks
  once the reader closes (no drain), and `hardware=sbsa` prints nothing on
  this fork, so `type=file,hardware=serial` remains the only usable channel.
- Panic code mapping in this tree: `0x07` = IRQ, `0x08` = **self-test**
  (not IRQ), `0x09` = power. The observed `code=0x08` after
  `MEM RESERVE PASS` is therefore an MMU/DMA self-test failure, and the
  banner's `log::dump_tail` replay is what makes the log look like a second
  boot.
- `ram_log` markers were added around the reclaim and DMA-window proofs;
  they appear in the panic replay even when serial is too slow live.
- Next step is a real debug channel: crosvm `--gdb` plus an aarch64-capable
  GDB, or a virtio-console/shared-memory log driver. More blind runs are not
  informative.
