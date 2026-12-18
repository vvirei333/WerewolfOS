#!/system/bin/sh
# Read-only Realme GT Neo 5 (ossi) GPU/host-driver probe. No root required.
echo "== props"
getprop ro.product.device; getprop ro.board.platform; getprop ro.soc.model
getprop ro.hardware.egl; getprop ro.hardware.vulkan
echo "== kernel"
uname -a; cat /proc/version 2>/dev/null
echo "== SurfaceFlinger GLES"
dumpsys SurfaceFlinger 2>/dev/null | grep -aE "GLES:|Vulkan|GPU missed" | head -10
echo "== device nodes"
ls -l /dev/kgsl-3d0 /dev/dri/card0 /dev/dri/renderD128 2>&1
echo "== vendor gpu libs"
find /vendor/lib64 /vendor/lib -maxdepth 3 \( -iname '*adreno*' -o -iname '*EGL*' -o -iname '*GLES*' -o -iname '*vulkan*' \) 2>/dev/null | sort
echo "== firmware (may be denied)"
ls -la /vendor/firmware 2>&1 | head -5
echo "== kgsl sysfs (may be denied)"
ls /sys/class/kgsl 2>&1 | head -5
