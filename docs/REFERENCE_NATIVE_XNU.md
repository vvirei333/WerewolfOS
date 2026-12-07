# Reference: native XNU on Snapdragon (OnePlus Pad 2 Pro)

[`yzddmr6/onepluspad-2pro-macos`](https://github.com/yzddmr6/onepluspad-2pro-macos)
runs macOS natively on a OnePlus Pad 2 Pro (OPD2413, SM8750 / Snapdragon 8
Elite, Adreno 830). It is the closest public reference for the bare-metal side
of Track 2: **XNU at EL1, the vendor's Gunyah still at EL2, no hosted process,
no KVM**.

This page records what the project does, which parts map onto the Y700
(SM8650 / Adreno 750), and what does **not** fit our no-flash constraint.

## Boot chain

```
XBL -> ABL (unlocked, unchanged; Gunyah stays at EL2)
  -> boot_a stage 0
       -> board UEFI -> UniXNU.efi menu on the ESP
            -> DarwinBoot reads BOOT.BIN
                 -> XNU (4 KiB pages) at EL1
                      -> native I/O Kit drivers -> macOS desktop
```

- `boot/stage0` keeps the stock Android kernel path when an Android layout is
  installed, and otherwise enters the built-in UEFI.
- `boot/darwin/DarwinBoot` is the loader that maps the kernel collection,
  builds Apple boot args and jumps to XNU.
- `boot/adt/` generates an **Apple device tree** from board facts; it is not a
  generic Linux FDT. `boards/<board>/board.toml` is the single source for
  addresses, GPIOs, rails, panels and timings.
- `kernel/patches/<xnu-version>/series` is the authoritative XNU patch order:
  imported `droidvm/`, `veil/`, `sm8750/` plus local patches.
- `drivers/soc/` is SoC-specific, `drivers/board/<board>/` is board-specific;
  Linux drivers are the readable specification, not a runtime dependency.

## Why it matters for us

Our D1 experiment already proved the important half: under crosvm + Gunyah,
EDK2 reaches `ExitBootServices` and jumps into XNU at EL1. The missing piece
was platform description, not virtualization. This project shows the complete
description pipeline:

| Problem we hit in D1 | What the reference does |
|---|---|
| loader publishes `DRAM extent base=0` | board/ADT describes the real RAM window; `/config/kernel-address` in the crosvm shim DT is the VM equivalent |
| Apple-style GIC/UART values from a shim DT | `boot/adt` emits the exact interrupt controller, timer and console nodes XNU expects |
| kernel needs a real Apple DT, not `linux,dummy-virt` | `boot/adt/dts/sm8750.dtsi` + Python generator build the ADT per board |
| no macOS userland path | `BOOT.BIN` (kernel collection + ADT + Data seed + project image + trust cache) and DarwinBoot |

The same repository also demonstrates the driver model we want to keep in
WerewolfOS: a board fact file, an SoC layer, a board layer, and XNU patches in
one ordered series. That maps cleanly onto our `platforms/<device>/` layout.

## What is reusable on the Y700

- **Boot shape**: Stage 0 -> UEFI -> DarwinBoot -> XNU is the same EL1/Gunyah
  handoff we exercise through crosvm; the loader logic (kernel mapping, boot
  args, ADT pointer) is the useful reading.
- **ADT generator**: `boot/adt/unixnu/devicetree.py` and `profiles.py` show how
  to describe `/chosen`, `/product`, memory, display and platform devices. The
  Y700 needs its own board file, not a copy of `erhai`.
- **Patch layout**: `droidvm/` and `veil/` patches are the same families we
  already track; `sm8750` is a close SoC sibling for SM8650 (pineapple vs
  pineapple-v2, Adreno 830 vs 750).
- **Driver layering**: `drivers/soc` + `drivers/board` + `board.toml` is the
  pattern to follow for a future native XNU port.

## What does not transfer directly

- **Flashing / data wipe**: their installer writes `boot_a`, creates APFS
  partitions and erases the tablet. Our track must stay RAM-only or
  Android-hosted; nothing in WerewolfOS will require that installer.
- **Primary VM vs crosvm VM**: they run XNU in the primary VM with real
  hardware; we run it in a crosvm-created Gunyah VM with virtio devices. Device
  drivers are therefore not the same problem: ours start with virtio + shim,
  theirs with UFS/DPU/KGSL/PMIC directly.
- **SM8750 vs SM8650**: SoC family is close, but UFS, display, PMIC, touch,
  Wi-Fi and GPU revisions differ. Board data must be collected from the Y700.
- **Apple inputs**: the macOS system image, SDK/KDK and `kernel.kc` are
  user-supplied and never redistributed, same rule we already follow.

## Keeping the two tracks honest

| Track | What runs | Where | Flash? | Status |
|---|---|---|---|---|
| OneiOS `xnuhost` | XNU as a Linux process on Android | userspace | no | reference only; `hw-backend=treble` unproven on Lenovo |
| This project | XNU at EL1 under vendor Gunyah | primary VM | yes (unlock + wipe) | reference for boot/ADT/drivers |
| WerewolfOS D1 | XNU at EL1 under crosvm + Gunyah | secondary VM, RAM-only | no | EDK2 + `ExitBootServices` + XNU entry reached; loader platform data is the current fix |

The three are complementary: OneiOS shows the switch/userland model, this
project shows the clean EL1 boot and driver layout, and our crosvm path is the
only one that fits "no flashing, Android intact".

## Reims: macOS on Windows (x86_64) — what transfers

[`tqmane/reims-manager`](https://github.com/tqmane/reims-manager) runs macOS in
a VM on Windows 11 x64:

```
Windows 11 -> WHPX -> Reims QEMU (qemu-system-x86_64) -> macOS VM -> Xcode
                         |  OpenCore + OVMF
                         |  reims-vgpu (host Vulkan)
                         +-> guest: ReimsMetalCompat kext + Lilu
                                    -> AppleParavirtGPUMetalIOGPUFamily
                                    -> metal2vulkan (Metal AIR/LLVM IR -> SPIR-V)
```

This is **not** an ARM64 path: WHPX and `qemu-system-x86_64` are x86, the
guest kext is an x86 kext, and OpenCore/OVMF is the PC boot chain. It cannot be
dropped onto the Y700. What does transfer is the GPU shape:

- macOS already has a **paravirtual GPU family**
  (`AppleParavirtGPUMetalIOGPUFamily`) for virtual machines. A host can expose
  a device that this driver binds to, then translate Metal on the host. That
  design exists on ARM64 too (Apple Virtualization.framework); it is the
  realistic long-term answer to "Metal on Adreno", alongside a virtio-gpu path.
- [`tqmane/metal2vulkan`](https://github.com/tqmane/metal2vulkan) is a second,
  native-Rust AIR/LLVM-IR -> SPIR-V translator, separate from
  [`steelbrain/metal2vulkan`](https://github.com/steelbrain/metal2vulkan). It
  is worth watching as an alternative shader backend feeding Turnip /
  NativeAdreno.
- The guest addon documents the exact kext/activation surface a macOS guest
  needs (`ReimsMetalCompat` + Lilu + boot-arg), which is useful when reading
  what an ARM64 kernel collection must contain instead.

Licensing is mixed (the manager is PolyForm Noncommercial; the QEMU fork,
vGPU and translator ship GPL/LGPL/MIT-style notices). Treat Reims as a
**read-only reference**; do not import its code into our MIT repositories.

Use case on Windows is Xcode in a VM; it is not native Windows Xcode, and the
project itself states that frame pacing and animation smoothness are below
native.

