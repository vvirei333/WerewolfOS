# Distribution payload

This directory carries everything the kernel repository intentionally does
not: the EL0 userspace and services, their third-party libraries, image
builders, OS assets and the clean base SFS image.

```
userspace/   silverd, Howl shell, native services, Android personality
third_party/ glib, Wayland, litehtml, smoltcp, TLS, stb
scripts/     image/GSI tooling, QEMU and VM launchers, dev.sh
assets/      banners, demos, screenshots
docs/        OS docs that are not in the top-level docs/ yet
tests/       userland fuzz targets
disk.img     clean base SFS image
```

The kernel submodule is built with this payload:

```sh
SILVER_USERSPACE_DIR=$PWD/os/userspace ./kernel/build_and_qemu.sh release --no-run
# or
os/scripts/dev.sh build android
```
