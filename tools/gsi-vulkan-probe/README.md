# GSI Vulkan surface probe

`vkheadlessprobe.c` runs on the host with `qemu-aarch64-static` against the
Android/Bionic sysroot and Termux SwiftShader ICD used in the GSI images. It
answers why the ANGLE-null images still end with HWUI
`mEglSurface == EGL_NO_SURFACE`:

```sh
$CC -I/path/to/vulkan-headers -fPIE -pie -Wl,-z,max-page-size=4096 \
    -o /tmp/vkheadlessprobe vkheadlessprobe.c
VK_ICD_FILENAMES=/path/to/vk_swiftshader_icd.json \
  qemu-aarch64-static -L "$ROOT" "$ROOT/system/bin/linker64" /tmp/vkheadlessprobe
```

Result collected 2026-12-17:

```text
instance extensions=14
  ext VK_EXT_headless_surface
  ext VK_KHR_surface
  ext VK_EXT_surface_maintenance1
  ext VK_KHR_get_surface_capabilities2
  ext VK_GOOGLE_surfaceless_query
has_VK_KHR_android_surface=0
vkCreateInstance=0
physical devices=1 rc=0
queue family=0 flags=0x7
vkCreateHeadlessSurfaceEXT=0x7fe300bad508 vkCreateAndroidSurfaceKHR=0x0
vkCreateHeadlessSurfaceEXT=0
headless support rc=0 supported=1 caps rc=0 extent=1280x720
```

Implications:

- Termux's Linux SwiftShader ICD exposes `VK_KHR_surface` and
  `VK_EXT_headless_surface`, but not `VK_KHR_android_surface`; the loader even
  returns null for `vkCreateAndroidSurfaceKHR`. ANGLE's Android window surface
  creation therefore fails (`eglCreateWindowSurface` -> `EGL_NO_SURFACE`), and
  `SkiaOpenGLPipeline::setSurface` returns false; the later draw hits
  `LOG_ALWAYS_FATAL("drawRenderNode called on a context with no surface!")`.
- `VK_EXT_headless_surface` itself works for a 1280x720 SwiftShader surface,
  so surfaceless/pbuffer EGL paths can initialize, but a headless surface does
  not queue buffers into an Android `ANativeWindow`/BufferQueue.
- Practical first-frame routes: force app windows to software rendering
  (disable HWUI hardware acceleration in `ViewRootImpl`), so apps draw through
  `Surface.lockCanvas`/`unlockCanvasAndPost` without an EGL window surface;
  or provide an Android-surface-capable Vulkan ICD/layer that also presents
  frames into the `ANativeWindow` BufferQueue.
