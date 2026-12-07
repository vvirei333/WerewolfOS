# OneiOS on the Lenovo Y700 (SM8650) — port notes

OneiOS (akshaynexus/OneiOS) runs iOS next to Android on rooted Snapdragon
phones. Its primary target, the Galaxy S24 Ultra, is **SM8650 + Adreno 750** —
the same SoC family and GPU as the Y700 (TB321FU). This file maps the Y700
onto OneiOS's parts; it is a port plan, not a claim that iOS boots here.

## Device facts (collected by the SilverAPK profile)

| | Y700 TB321FU |
|---|---|
| SoC / platform | SM8650 / `pineapple` |
| Kernel | 6.1.124, 4 KiB pages, Android 16 / API 36 |
| Root | Magisk, no `/dev/kvm`; `/dev/gunyah` present |
| GPU | Adreno 750 v2 (`/dev/kgsl-3d0`, EGL/Vulkan `adreno`) |
| Panel | 2560x1600 |
| Missing | `/dev/udmabuf` (OneiOS shares guest GPU pages through it) |
| Form | tablet |

## How OneiOS maps onto it

| OneiOS part | Y700 status |
|---|---|
| `xnuhost` (hosted XNU process) | buildable in principle; `hw-backend=treble` fits Lenovo ZUI; needs a Y700 row in `runtime/bridges/hw/host_device.c` |
| `vm-backend=gunyah` (native-EL1 XNU via `bin/oneios-gunyah`) | **the interesting path**: we have Gunyah and no KVM; host-tested upstream, never booted on a phone |
| `kernel.kc` + image set | must be produced by the user from an IPSW they own; never shipped |
| NativeAdreno | A750 is in the same family as the verified A740; needs a host row and KGSL permissions |
| NativeMetal + metal2vulkan/Turnip | works through KGSL; `/dev/udmabuf` absence is the known gap |
| Display helper | surfaceflinger layer; tablet 2560x1600 mode |
| Input | evdev touch + side keys; collect the exact names before porting |
| OneOS switch | Samsung-specific; a Treble/GSI switch or a plain "stop framework, start xnuhost" is needed for Lenovo |

## Draft host profile (documentation only upstream)

`profiles/host-legion-y700-sm8650.toml` — a sketch, corresponding to the
fields in `profiles/host-galaxy-s24-ultra-sm8650.toml`:

```toml
[host]
label = "Lenovo Legion Y700 (2025)"
model_prefix = "TB321FU"
codename = "TB321FU"
soc = "SM8650"
platform = "pineapple"
form = "tablet"

[gpu]
chip_name = "Adreno 750"
kgsl_device = "/dev/kgsl-3d0"
path = "virtio-gpu 3D -> drm2kgsl -> KGSL"

[display]
native_resolution = "2560x1600"

[firmware]
kernel = "6.1.124, 4 KiB pages"
selinux = "enforcing"
root = "Magisk"
```

Everything else (touch/pen key names, GPU chip id, panel refresh) must be read
from the tablet with `getevent -lp`, `kgsl`, and the live FDT.


## GPU stack for iOS on Adreno (the OneiOS pipeline)

Rendering from iOS to the phone's Adreno goes through four projects, in this
order:

```
SpringBoard / CoreAnimation
        │  Metal
        ▼
[NativeMetal](https://github.com/Droid-VM/NativeMetal)      Metal device/API frontend for XNU
        │  Metal → Vulkan
        ▼
[metal2vulkan](https://github.com/steelbrain/metal2vulkan)  shader/API translation (AIR → SPIR-V, Metal device over Vulkan)
        │  Vulkan
        ▼
Turnip                                                   Mesa's open-source Adreno Vulkan driver (ships with OneiOS)
        │
        ▼
[NativeAdreno](https://github.com/Droid-VM/NativeAdreno)    XNU kernel GPU driver (AGXAccelerator), commands + scanout
        │  KGSL ioctls
        ▼
/dev/kgsl-3d0  (Android vendor kernel)  →  Adreno 750
```

Hosted mode (`xnuhost`) uses the same lower half differently: the guest's
virtio-gpu 3D context is served by Droid-VM's `drm2kgsl` on `/dev/kgsl-3d0`,
and guest pages are shared through `/dev/udmabuf`.

Status and Y700 fit:

- **NativeAdreno** is verified for A740 on SM8550; the OneiOS device forks
  carry A750/A830 work. The Y700 is **Adreno 750 v2** on SM8650, so an A750
  row (chip id, KGSL fences, power) is the first thing to port.
- **NativeMetal** currently runs a GPU-composited desktop on SM8550 (“sheng”
  hardware); first-use shader compilation is slow and there is no complete
  precompiled UI pack.
- **metal2vulkan** provides both the shader translation and a Metal device API
  backed by Vulkan; it is the piece that lets Apple's Metal clients run on
  Turnip. A second implementation,
  [`tqmane/metal2vulkan`](https://github.com/tqmane/metal2vulkan), translates
  Metal AIR/LLVM IR to SPIR-V in Rust and is used by the x86-only Reims VM; it
  is a useful cross-check for shader coverage, not an ARM64 drop-in.
- **Turnip** comes with the OneiOS runtime; on the Y700 it needs the Adreno 750
  device id and the usual KGSL/Turnip pairing.
- **`/dev/udmabuf` is missing on the Y700**; DroidVM ships
  `udmabuf-gki-6.1.ko`, which is the obvious first module to load (RAM-only)
  before expecting GPU sharing.

## Blockers, in order

1. **`/dev/udmabuf`**: load DroidVM's `udmabuf-gki-6.1.ko` (or build one) — without
   it the GPU sharing path OneiOS uses is unavailable.
2. **A Y700 row in `runtime/bridges/hw/host_device.c`** and a Treble bridge pass
   (Lenovo HAL names, evdev capabilities, backlight/DRM paths).
3. **`vm-backend=gunyah`** on a real phone: upstream marks it host-tested only.
   Our D1 experiment already gets XNU's loader to `ExitBootServices` and jumps
   into the kernel under crosvm+Gunyah before a synchronous exception, so the
   remaining work is the platform handoff (GIC/timer/video), not Gunyah itself.
4. **IPSW/kexts**: user-supplied. The APK can stage and verify, never ship.

## Switch model: OneLineage

[OneLineage](https://github.com/WeWaffles/OneLineage) is the reference for the
"run a second system without flashing" part: it stages a GSI under
`/data/local/tmp`, bind-mounts patched host files, pivots into a container
with its own zygote/system_server, relabels the staged `/data`, and returns to
One UI in place. For the Y700 the same shape applies to a Darwin/iOS session:

1. stage the runtime + image set under `/data/local/tmp/oneios` (or `silver`);
2. stop only the Android framework processes needed to free the display and
   memory (not the vendor HALs);
3. start `xnuhost`/the VM, bind the display helper over surfaceflinger;
4. return by stopping the guest and restarting the framework.

Lenovo is not Samsung, so the Samsung-specific bind list and SELinux labels
must be replaced by a Treble/GSI-style set. Nothing is flashed and `/data`
stays the only writable location.

## What we already proved

- PureDarwin XNU boots to a root shell in QEMU (D0).
- The same image under crosvm+Gunyah reaches EDK2, `ExitBootServices`, and the
  XNU entry. With `--simplefb` the synchronous exception disappears, but the
  loader still publishes Apple-style facts: `DRAM extent base=0x0` and
  `gic3 0x3FFF0000/0x3FFD0000`, while the live guest map is RAM at
  `0x80600000` and GICv3 at `0x08000000`. XNU therefore runs against the wrong
  physical map and stays silent.
- Next fix is in the loader's device-tree/boot-args builder: publish the live
  `/memory`, GICv3 and UART from the FDT that crosvm passes, not the Apple
  constants. That is the same class of work OneiOS does in its native-VM
  kernel and loader.
- The upstream loader source ([PureDarwin/xnu-loader](https://github.com/PureDarwin/xnu-loader),
  `src/devtree.c`) hardcodes `XNU_LOADER_DRAM_BASE` to `0` (Apple) or
  `0x40000000` (QEMU virt). For crosvm/Gunyah it must be **`0x80600000`**
  (or read from `/memory`). Building it needs `gnu-efi` for aarch64, which is
  not installed on this host yet — the next concrete step is a small
  `XNU_LOADER_CROSVM` define plus an aarch64 gnu-efi build.
