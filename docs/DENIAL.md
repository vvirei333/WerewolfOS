# Denial WM on WerewolfOS

> Status: PARTIALLY IMPLEMENTED — the stack boots and drives the kernel's
> graphics path; the first rendered desktop frame is the current milestone.
> Denial is a standalone Wayland compositor project (denialwm/denial), not a
> theme or a shell over another compositor, and is unrelated to Phosh.

## Upstream sync (2026-12-05)

`build/denial-git` was updated from v0.6.11 (`b6e03a69`) to v0.6.13
(`d3b7e65b`, 25 commits). What changed for this port:

- **Engine ABI is now `3.47.5.denial3`** (per-output frames and scene-change
  reports). A Flutter bundle built against the previous engine is rejected;
  the shell must be rebuilt with the matching denial engine and SDK.
- **Direct scanout is on by default.** It probes overlay/primary planes,
  `IN_FORMATS` and `TEST_ONLY` commits. Silver's KMS path currently exposes
  only the primary plane, so the boot-session scripts set
  `DENIAL_PLANES=off` and compose every frame. `observe` is the next step
  once the plane contract is implemented; failures are also supposed to
  degrade to composition on their own.
- **Settings and Welcome moved to GPUI/Vulkan**, replacing the Flutter
  Settings app. They are not needed for the first shell frame; the image also
  needs the Vulkan loader only for Settings.
- New `frame-demand` crate and reworked refresh-rate switching
  (no-modeset rate changes for fullscreen content). Our one-CRTC KMS path
  ignores it until the output scheduler can query seamless rates.
- The local iOS 6 palette (`ShellColorScheme.ios6`) was re-applied on top of
  the new tree; it is the only local modification.

## What Denial is

deniald is a Wayland compositor (Smithay) with an **embedded Flutter engine**
for its UI. The UI is an AOT Dart bundle (`libapp.so`) driven by the
engine's threads; the compositor side is Rust. Denial ships its own Flutter
engine fork (denialwm/flutter, branch `denial/3.47.5`).

## How it talks to Silver

```
deniald (Linux task, glibc)
 ├─ Smithay DRM backend ──► kernel DRM/KMS (drm.rs, virtio-gpu)
 │    atomic commits, fencing props, syncobjs, dumb buffers
 ├─ EGL/GLES ──► Mesa llvmpipe ──► GBM ──► kernel udmabuf + DMA-BUF sync files
 ├─ Wayland frontend (wayland-1) ──► kernel AF_UNIX + SCM_RIGHTS
 ├─ libseat/seatd ──► kernel AF_UNIX listener
 ├─ Flutter engine threads ──► clone/futex/epoll/timerfd semantics
 └─ evdev/libinput ──► /dev/input (not wired yet, PLANNED)
```

Kernel UAPI implemented for this stack (all IMPLEMENTED, verified by
deniald reaching each stage):

- DRM modesetting + atomic commits (TEST_ONLY and real), plane
  IN_FENCE_FD / CRTC OUT_FENCE_PTR properties, page-flip events, syncobj
  family, DRM_CAP_SYNCOBJ.
- udmabuf controller: UDMABUF_CREATE over memfds (modern ioctl number),
  DMA_BUF_IOCTL_EXPORT_SYNC_FILE (signalled eventfd-backed fence fds) —
  the chain llvmpipe needs for EGL_ANDROID_native_fence_sync.
- glibc-level compatibility: ENOTTY/EBADF isatty semantics, STATX_MNT_ID +
  fdinfo, signalfd, logind-absent paths (a libsystemd shim is staged into
  the image; see DESIGN_DECISIONS.md).

## Boot path

`tools/build_glibc_denial.py` stages one SFS image with the Alpine boot
chain, the Debian arm64 glibc runtime, the denial release packages and the
engine; `boot-session` runs seatd, then
`deniald --flutter-bundle /usr/lib/denial/flutter --wayland --no-xwayland
--software-rendering`. Software rendering (llvmpipe, LP_NUM_THREADS=1) is
deliberate for QEMU; the same UAPI path serves real GPUs later.

## Current stop (see STATUS.md)

The engine session starts (display/raster/io threads alive, idle in futex
waits) but the first frame is not produced: no DRM atomic commit is issued
after engine start, and scanout buffers stay black. The external
`/sfs/wl-client` probe now completes the Wayland registry handshake and
receives the global list, but deniald then stops dispatching it: the event
loop spins level-triggered on the listener and client sockets without reading
the follow-up bind/shm-pool messages. This dispatch livelock is the current
suspect for the missing frame clock.

## Layers Denial brings to the table

| Layer | Role |
|---|---|
| Wayland frontend | clients, surfaces, buffers via shm/dmabuf |
| Compositor core | scene graph, output topology, damage |
| Flutter runtime | engine host, platform channels, texture registry |
| Authentication | PAM/logind-absent fallbacks, lock screen |
| Portals/services | portal IPC, notification server, settings |

These run as part of deniald; WerewolfOS treats Denial exactly like any
other Linux desktop stack — no special kernel knowledge.


## 2026-12-08 — crosvm/Gunyah (Lenovo Y700) bring-up status

Canonical detail: `silver-kernel-hist/docs/denial-bringup-2026-12-08.md` and
`silver-kernel-hist/docs/block-fix-2026-12-08.md`. This is the cross-project
summary.

### virtio-blk
- `CNTFRQ_EL0` is **0 under Gunyah**. All deadline math must use
  `timer::counter_hz()` (19.2 MHz fallback); reading the register directly
  made every request time out on its first poll.
- The used-ring index is **not reliably visible** to the guest. Completion is
  the DMA'd per-descriptor-triplet status byte, polled with a 200 ms counter
  deadline.
- Per-poll `dc ivac` was removed (the shared guest-RAM blob is assumed
  coherent); one data invalidate remains on successful reads.
- Request errors **fail-stop**: an in-place device reset can block on an MMIO
  read with IRQs disabled. The `DEVICE_LOCK` spin is bounded.
- `MAX_SECTORS = 128` (64 KiB batching).

### Denial on the Y700
- `WerewolfOS.img` boots to `WEREWOLF: starting Denial session...` in seconds;
  the kernel colour-bar test pattern is visible over VNC.
- The Linux init image load then stalls intermittently, and some boots take an
  EL1 instruction abort at `exception_vectors+0x200`
  (ESR `0x8600000x`; one captured frame: task 2, SPSR EL1h with DAIF masked,
  empty argv). This is not yet a userspace-only failure.
- **No first Denial frame yet.** The next probe is an audit of IRQ-masked
  sections that can block/yield, plus a non-UART heartbeat to distinguish
  "spinning in kernel" from "blocked in userspace".

### Host safety
- Do **not** read the crosvm guest memfd (`/proc/<pid>/fd/6`): every session
  that did ended with a tablet hard reset.
- One VM start per boot. Reboot to clear Gunyah label leaks, then
  `insmod gunyah-kvcalloc-gki-6.1.ko` and `gunyah-host-share-gki-6.1.ko`,
  `ulimit -l unlimited`, `DROIDVM_SHIM_PARCEL_MB=512`.
- Never combine `--pmem` with `--block` on the same image.
