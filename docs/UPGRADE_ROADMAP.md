# Full upgrade roadmap — kernel + OS

Status: 2026-12-07. Order is dependency-driven, not wish-driven. Each item has
an acceptance check; nothing is "done" without one.

## Phase 0 — land the boot chain

| Item | Acceptance |
|---|---|
| silverboot container + menu | QEMU: menu → kernel at a non-overlapping address → shell |
| Y700 VM bring-up | kernel linked for the crosvm payload `0x80600000` with the identity window at `0x80000000`; crosvm + Gunyah starts it on Android, `kernel_main` and the early NS16550 console are reached. Next: stable FDT access, virtio-pci/ITS, virtio-blk/SFS. Fastboot is not used |
| OS image builder | `platforms/<board>` produces `boot.img` from the kernel submodule |

## Phase 1 — kernel core upgrade (Silver)

| Area | Work | Acceptance |
|---|---|---|
| Memory | untyped regions, capability derivation, guard pages, W^X, KASLR slide | write to kernel text faults; capability tree test |
| Handles | rights, duplicate/transfer, wait signals | 1M handle round-trips, no leaks |
| VMOs | shared memory objects, COW, DMA pinning | framebuffer + disk buffers share one VMO |
| IPC | register fast path, zero-copy, cancellation | 1M round-trips/s on QEMU, allocation-free |
| Scheduler | per-CPU queues, priority inheritance, deadline timers, big-core preference | audio/display max latency measured |
| Drivers | reincarnation supervisor, manifests, IRQ affinity | kill -9 a driver → restart, devices re-granted |
| Observability | 64 KiB boot ring, ramoops dump, per-task counters | ring survives a forced panic |

## Phase 2 — OS upgrade (WerewolfOS)

| Area | Work | Acceptance |
|---|---|---|
| init | launchd-style jobs, socket activation, KeepAlive | `silverd` restarts `net_server` and a driver |
| IPC | XPC-like typed interfaces over channels | generated stubs + one real service |
| security | signed bundles, entitlements, pledge/unveil, TCC prompts | an unsigned bundle is refused; a denied path returns EACCES |
| storage | SFS journal/replay, checksums, per-task namespaces | power-cut simulation replays cleanly |
| userland | shell, toolbox, settings, notifications | daily console session without leaks |

## Phase 3 — graphics (Denial + Adreno)

| Item | Source to study | Acceptance |
|---|---|---|
| DRM/KMS for SM8650 | Linux `msm` (DPU/DSI), zorn display | panel up, page-flip, vsync |
| Adreno 750 init | zorn, freedreno/Turnip | GPU probe, ring, fence IRQ |
| Turnip + Metal bridge | AdrenoMetal, metal2vulkan | Denial composites on GPU |
| Damage tracking | Smithay/Denial | idle desktop < 5% CPU |

## Phase 4 — device completeness

Wi-Fi, Bluetooth, audio, battery/charger, thermal, suspend, USB (CDC-ACM log),
camera (optional), sensors.

## Borrowing map

| Source | Take | Do not take |
|---|---|---|
| XNU | Mach ports, task/exception ports, IOKit power model, libkern | monolithic driver zoo |
| iPadOS ports (sheng, guacamole, zorn) | display page-flip, GPU fence IRQ, timebase fixes, touch protocols | SPTM emulation, Apple binaries |
| Linux | msm DRM/KMS, regulator/PMIC, UFS, Turnip | GPL code copied into APSL/BSD files |
| Fuchsia | handle rights/signals, VMOs, component manifests | Zircon ABI |
| seL4 | untyped memory, capability derivation | formal proof scope |
| MINIX 3 | driver reincarnation | server architecture wholesale |
| OpenBSD | pledge/unveil | kernel internals |
| Plan 9 | per-task namespaces | 9P as the only IPC |
| Redox | URL/scheme resource names | its kernel ABI |

## Rules

1. One change per commit, with a test.
2. No board name in the kernel; board data lives in `platforms/`.
3. No Apple/Linux code copied; interfaces and ideas only.
4. Every phase keeps QEMU green before touching hardware.
