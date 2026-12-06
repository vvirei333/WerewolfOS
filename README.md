# WerewolfOS

Distribution repository: the boot path, board data, drivers and images that
turn the **Silver microkernel** into a working system.

The kernel itself lives in a separate repository,
[`vvirei333/Silver-microkernel`](https://github.com/vvirei333/Silver-microkernel),
and is consumed here as a pinned submodule (`kernel/`). This repository never
vendors kernel sources.

## Layout

```
kernel/        git submodule → Silver-microkernel (pinned commit)
bootloader/    silverboot: universal menu, payload container, USB log bridge
platforms/     board data: DTS/FDT dumps, manifests, boot-image builders
               ├─ redmi10c-fog/
               └─ legion-y700-kirby/
drivers/       user-space driver tasks (touch, sensors, ...)
configs/       image/profile configurations
tools/         image assembly, packing, diagnostics
firmware/      board firmware notes and non-Apple blobs (never committed raw)
docs/          OS-level documentation
```

## Build model

1. `git submodule update --init --recursive` → kernel at the pinned commit.
2. Build the kernel with its own `./build_and_qemu.sh release --no-run`.
3. The platform builder (`platforms/<board>/...`) packs the kernel image plus
   the selected userspace payload into a RAM-only boot image.
4. `silverboot` (or `fastboot boot`) loads it without touching flash.

Kernel and OS are separate on purpose: the kernel has no board names, no
bootloader, no display menu. Everything device-specific is here.

## Status

- Kernel split: done, kernel repository builds standalone with the toolbox.
- Bootloader: skeleton (`bootloader/README.md`), P0 in progress.
- Platforms: Y700 FDT/hardware data collected; fog builder carried over.
- Images: not built yet in this repository.

## Rules

- Never flash from this repo; builders produce images only.
- A board manifest may name GPIOs and panel timings, never kernel addresses.
- The kernel ABI is versioned; a mismatch must fail closed.
