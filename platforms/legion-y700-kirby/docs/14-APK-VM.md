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
