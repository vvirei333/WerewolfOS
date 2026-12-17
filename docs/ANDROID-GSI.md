# Android 16 userland: the crDroid GSI

**Honest status: the Android userland in the current bring-up is not built by
WerewolfOS.** It is the crDroid 12.12 Generic System Image (GSI), an
AOSP-derived Android 16 userspace. The Silver microkernel remains ours; the
GSI supplies `/system`, the APEX payloads and the Android runtime.

This document records exactly what the image is, where it came from, how it is
being fitted to the kernel, and what still does not work.

## Source and identity

| Field | Value |
|---|---|
| File | `crDroid-12.12-GSI_treble_arm64-ab-VANILLA-20260922.img.xz` |
| SHA-256 (xz) | `b0797c0c93b7fbfbae4cec0e7440fd6f0527abbbc891cc57ac186445d5ef5871` |
| Decompressed | `crDroid-a16.img`, 2,934,730,752 bytes |
| SHA-256 (img) | `5595851f2f6a1f341000d085276bbe28ca584f25ab04236270ece828c27005d0` |
| Filesystem | ext4, system-as-root |
| Android | 16 (SDK 36.1) |
| Build | `BP4A.251205.006`, `ro.build.type=user`, `ro.build.tags=release-keys` |
| Product | `generic` / `mainline`, arm64 A/B, VANILLA (no GApps) |

The image is a **user** build (`ro.debuggable=0`). Its ART is therefore the
userfaultfd configuration, not the read-barrier configuration used by a
userdebug device build. That single fact decides the integration strategy
below.

## What the image contains

`debugfs`/7-Zip inspection of the decompressed image:

- `system/` — the full Android platform: `bin/`, `lib64/`, `etc/`, `framework/`,
  `usr/`, `product/`, `system_ext/`, `build.prop`.
- `apex/` — the APEX packages (`.apex`/`.capex`) for ART, i18n, runtime,
  tzdata, adbd, adservices, and the rest of the boot class path.
- `bootstrap-apex/`, `linkerconfig/` (empty in the image; namespace config is
  generated at first boot), `etc/`, `vendor/`, `odm/`.
- No prebuilt `boot.art`/`boot.oat`: a GSI compiles its boot image on first
  boot (`odrefresh`/`dex2oat`) into `/data`.

The useful parts for the Y700 bring-up are the **complete Android 16 closure**:
framework jars, `lib64` (including `libandroid.so`, `libicu*`,
`libnativehelper`), `public.libraries.txt`, linker config, ICU data and
tzdata. Those are what a hand-assembled image kept missing.

## Integration strategy (current)

1. The GSI is decompressed on the host; the tree is treated as a **donor**.
2. The kernel keeps the **device ART** (Lenovo Y700 userdebug build,
   read-barrier / `concurrent-copying=true`) and its boot image patched to
   match. This avoids `userfaultfd`, which the kernel does not implement yet.
3. Missing platform pieces are copied from the GSI or from the device APEXes
   into the SFS image at the paths the runtime actually resolves. SFS is
   mounted at `/sfs`, `/system` and `/apex` from the **same image root**, so a
   guest path `/apex/com.android.i18n/lib64/libicu_jni.so` is stored as
   `com.android.i18n/lib64/libicu_jni.so` inside the image (the `apex/`
   directory inside the image is `/system/apex`, not `/apex`).
4. The boot image is multi-image: the primary `boot.oat` and every component
   `boot-*.oat` must carry the same `concurrent-copying` value. The image ships
   `concurrent-copying=false`; all components are patched to `true` and the
   OAT key-value-store size is decremented accordingly.
5. A linker namespace config is installed at `/system/etc/ld.config.arm64.txt`
   (the image's generated `/linkerconfig` does not exist). It is the device
   config, with the ART namespace made non-isolated so the JNI closure can be
   resolved while the SFS layout is still being completed.

## Coherent GSI closure (2026-12-12, later)

The mixed image is replaced by a single GSI closure built by
`os/scripts/build_gsi_image.py` in this distribution repository. It lays down the GSI
`/system` subset (`lib64`, `framework`, `etc`, `usr`, the binaries zygote
needs) plus the extracted ART, runtime, i18n, tzdata, statsd, profiling and
conscrypt APEX trees, a merged-namespace `ld.config.arm64.txt`, and the
freestanding property/log/exit shims. Guest `/apex/<name>/...` is stored as
the image's `<name>/...`, and `/system/bin/linker64` is a real file because
the kernel's ELF loader wants a real `PT_INTERP`.

With it the GSI's own linker, `app_process64` and `libart.so` run:

- the linker resolves the GSI SONAMEs and loads `app_process64`;
- `AndroidRuntime` prints `START com.android.internal.os.ZygoteInit`;
- the property shim supplies `ro.product.cpu.abilist64=arm64-v8a` and sets
  `ro.dalvik.vm.enable_uffd_gc=false` (the kernel has no userfaultfd).

The next blocker is the **boot image**. A user-build ART refuses to
initialise without one, and a GSI ships no prebuilt image (a real first boot
runs `odrefresh`/`dex2oat`). Passing `-Xnoimage-dex2oat` without a location
aborts in `GetDefaultBootImageLocation` (`Check failed: !location.empty()`);
a placeholder at `/system/framework/arm64/boot.art` gets past that check and
the runtime enters boot-class-path initialisation. Generating a real image
with the GSI's `dex2oat64`/`odrefresh` is the next concrete task.

## Current state (2026-12-12)

The early zygote closure is now stable enough to reach Android's own preload
path:

- `libicu_jni.so`, `libjavacore.so` and `libopenjdk.so` load with
  `icudt76l.dat` and tzdata.
- ART allocates its threads (TLS now survives `clone` without `CLONE_SETTLS`),
  starts the generational CC collector, builds the priority-to-niceness map
  and resolves the `System` class loader.
- `uname.release` is `6.6.0-silver`; ART's `art::membarrier` refuses to issue
  the syscall below 4.14, so the old `1.0.3` string made it report a false
  ENOSYS. The runtime now issues QUERY / REGISTER / EXPEDITE and the
  FaultHandler warning is gone.
- `sigwaitinfo` blocks for a NULL timeout (bionic semantics) and
  `F_SETPIPE_SZ`/`F_GETPIPE_SZ` succeed, so the signal thread and the pipe
  setup no longer log spurious failures.

The remaining stop is in the **preloaded graphics path**: zygote loads
`libhwui`/`libandroid_runtime` and branches into a `udf` at the end of a
libhwui function (offset `0x6b63ac` in the image's copy), i.e. a virtual call
lands on a function's trap instead of its entry. The image currently mixes
the Lenovo device's `/system/lib64` (built for the Snapdragon's ARMv8.2
baseline) with the GSI framework jars, so this is an ABI/version mismatch
question rather than a missing syscall. The next decision is whether to use a
consistent device closure or a consistent GSI closure (the latter needs a
userfaultfd implementation or a rebuilt ART).

`ldapr*`, `ldadd*`, `swp*`, `cas*` and `ldapur*/stlur*` are emulated in the
kernel for CPUs without ARMv8.1-LSE, and the PAC register forms
(XPACI/XPACD/PACIA/AUTIA) are skipped like the HINT-space aliases. This is
what lets QEMU `cortex-a72` run the same Android binaries as the tablet; a
CPU with LSE/PAuth executes them natively and the emulation is inert.

## Boot image generation (2026-12-12, latest)

`os/scripts/build_gsi_image.py` now also installs a dex2oat boot image:

- `--boot-image-dir` puts the primary `boot.art`/`boot.oat`/`boot.vdex` and
  the named components under `/system/framework/arm64/` (and a copy under
  `arm64/arm64/`, which is where ART probes named components).
- `--apex-info` installs the `apex-info-list.xml` whose `lastUpdateMillis`
  values must match the APEX-version string recorded in the oat.
- The image is compiled on the tablet with the GSI `dex2oat64` and the GSI
  libs, with `--dex-location` mapping every jar to its guest path. Compiling
  with the host paths made ART reject the image's dex locations.

`silverlog` now implements the new liblog logger ABI, so libbase LOG(FATAL)
messages from libart reach the console instead of vanishing.

The runtime now validates the image and stops at one specific mismatch:

```
ValidateOatFile found read barrier state mismatch
  (oat file: false, runtime: true)
```

The oat records `concurrent-copying=false` (the same value as the stock
device image), while this libart's `gUseReadBarrier` is true. Both files come
from the same GSI ART APEX, so the next task is to find the odrefresh
flag/state that makes dex2oat emit `concurrent-copying=true` (or to run a
libart whose read-barrier state is false). The plugin/JDWP, APEX-version and
dex-location failure modes found along the way are fixed.

## Boot image accepted; ZygoteInit preload (2026-12-12, latest)

The read-barrier mismatch is solved: on arm64 ART keeps
`gUseReadBarrier=true` when userfaultfd GC is unavailable, while the GSI
dex2oat compiles `concurrent-copying=false` unless it sees
`ro.dalvik.vm.enable_uffd_gc=false`. Compiling with the property shim
preloaded produces `concurrent-copying=true` and the image is accepted.

The kernel's built-in `BOOTCLASSPATH` and `DEX2OATBOOTCLASSPATH` now list
exactly the 15 jars of this closure (art, conscrypt, i18n and the framework
jars) instead of the device's full APEX list, and the GSI's
`/system/etc/preloaded-classes` (which names classes from missing APEX
jars) is replaced by an empty list so preload resolves classes lazily.

Observed flow now: the image loads, ART initialises, `ZygoteInit` starts,
and `libicu_jni`, `libjavacore`, `libopenjdk` load through the GSI linker
namespaces (`com_android_art`, `com_android_i18n`). Zygote then dies with
`NoClassDefFoundError: Class not found using the boot class loader` during
preload. The next step is to capture the missing class name and check
whether the named boot-image components (only the primary image seems to be
entered) are the cause.

## Host stand (QEMU) versus the tablet

`os/scripts/dev.sh android` and `os/scripts/dev.sh android-vm` now share an
identical feature list and differ only in placement (DRAM base / Gunyah
identity profile); neither enables `smp`, because both machines boot one
vCPU. The QEMU profile is built into a separate target directory so the
device image is not invalidated by a host run.

## Host stand (QEMU) versus the tablet

The kernel now boots the same SFS image in QEMU `virt` (single vCPU) to the
Howl prompt. The QEMU path had never received a timer interrupt:
`driver_resources::gic_bases()` returned `None` for the `Qemu` platform, so
`gic::init()` bailed out and the old `TIMER TEST` line only measured
`CNTPCT`. The QEMU GICv2 bases (`0x0800_0000` / `0x0801_0000`) are now bound
when the tree does not describe a controller, and the idle task receives the
periodic tick.

With that fixed, `app_process64 --zygote` in QEMU reaches the dynamic linker.
Its first stop was `RETAA` (a signed return): QEMU `cortex-a72` has no
FEAT_PAuth. The kernel now emulates `RETAA`/`RETAB` as the plain `RET` they
wrap, which is the standard way to run PAC-instrumented binaries on non-PAC
hardware. The linker then gets as far as bionic's locale/global
initialisation and faults on `ldr x0, [x0, #2568]` with `x0 == 0`; that is a
bionic initialisation issue, not PAC. The same image on the tablet reaches
`ZygoteInit`. The host stand is therefore usable for kernel and early-userland
work, while the tablet remains the reference for the ART/JNI path.

## Bring-up state (2026-12-11)

Verified on `adb -s HA2C7R5Q` with crosvm/Gunyah, 2 vCPUs:

- The kernel boots the SFS image, mounts `/system` and `/apex`, and starts
  `app_process64 --zygote`.
- ART loads the patched multi-image boot image, prints
  `START com.android.internal.os.ZygoteInit uid 0`, initialises the
  generational CC collector, the APEX namespaces and the i18n APEX.
- `libicu_jni.so` loads successfully, including `icudt76l.dat` and the tzdata
  directory.
- The full early JNI closure loads: `libicu_jni.so`, `libjavacore.so`,
  `libopenjdk.so` (with `icudt76l.dat`, tzdata and the statsd libraries).
- The kernel now exports real `AT_HWCAP`/`AT_HWCAP2` from the ID registers,
  so ART no longer logs the `-a53,-crc,-lse,-fp16,-dotprod` mismatch.
- Unrepairable EL0 faults are delivered as SIGSEGV with a proper siginfo
  (`SEGV_MAPERR`/`SEGV_ACCERR`, `si_addr`), and `futex` requeue succeeds.
- Signal dispositions are inherited across fork/clone (process state in
  Linux) and `rt_tgsigqueueinfo` is accepted, so the forked zygote task runs
  ART's handler instead of dying with bionic's resend error.
- Current stop: a **genuine null read** in AOT/native code. ART's handler now
  runs and re-raises, so the process exits with the expected status 139. The
  next task is identifying that null (tombstone or a kernel-side fault-PC
  record); the signal plumbing itself is no longer the blocker.
- Also open: `membarrier` still reports `ENOMEM/ENOSYS` to ART's fault handler
  (non-fatal at this point), and a process abort can still end in an EL1
  exception in the kernel teardown path.

There is **no Android desktop** yet: zygote, the property service, logd,
`/dev/socket`, SELinux stubs and `system_server` are still ahead.

## Why not use the GSI's ART directly

The GSI's `libart.so` is a user build. Its GC path is `gUseUserfaultfd`, which
needs `userfaultfd(2)` (and the `UFFDIO_*` ioctls) in the kernel. The Silver
kernel does not implement it yet. Swapping to the GSI ART would replace the
current "staged JNI closure" problem with a kernel feature gap.

The planned order is therefore:

1. finish the native JNI closure with the device ART (current step);
2. reach a stable zygote and the property/socket services;
3. implement `userfaultfd` (or generate a read-barrier boot image in-guest);
4. only then consider moving to a GSI-native ART.

## Licensing and attribution

The GSI is crDroid, built from AOSP sources. It is **not** covered by the
WerewolfOS/Silver licence. AOSP components are Apache-2.0; crDroid additions
carry their own licences. The image is used locally for bring-up and is not
redistributed by this repository. Do not commit the 2.9 GB image or its
decompressed tree; keep only hashes, scripts and notes here.

## Full boot class path and a matching ART build (2026-12-12, latest)

Zygote preload now completes: `preloadClasses`, `cacheNonBootClassPathClassLoaders`,
`Resources.preloadResources`, `preloadSharedLibraries`, `preloadTextResources`,
`WebViewFactory`, `HttpEngine.preload`, `endPreload`, `AndroidKeyStoreProvider`
and `warmUpJcaProviders` all run, and `gcAndFinalize` performs a full
concurrent-copying GC.  Getting there required four independent fixes.

### 1. The boot class path is the union of all APEX fragments

A GSI's boot class path is not the 15 jars a boot image happens to contain:
`derive_classpath` merges `/system/etc/classpaths/bootclasspath.pb` with the
`/etc/classpaths/bootclasspath.pb` fragment of every APEX.  The runtime was
therefore missing `android.provider.DeviceConfig` (configinfrastructure),
`android.net.Network` (tethering/connectivity), `android.util.StatsEvent`
(statsd) and dozens of other module classes, and died with the preallocated
`NoClassDefFoundError` on the first preloaded class that referenced one.

ART explicitly supports a class path longer than the image:

> The boot image did not contain all boot class path components. Load the rest.

so the kernel's `BOOTCLASSPATH`/`DEX2OATBOOTCLASSPATH` now list the 15 image
components followed by the 31 module jars from the APEX fragments, and the
image carries those jars under `/apex/<module>/javalib/`.  Class verification
counts went 350 -> 360 -> 556 -> 561 as the missing jars were added.

### 2. `libart` must be loaded once

The device `ld.config.txt` allows `/apex/com.android.art/${LIB}` from both the
default namespace and `com_android_art`.  `app_process` loads `libart.so` into
the default namespace, then `libopenjdkjvm.so` (needed by `libopenjdk.so`,
loaded in `com_android_art`) pulls a *second* copy.  `JVM_NativeLoad` then
resolves `art::Runtime::instance_` against the second copy, which is null, and
faults at `[null + 632]`.

Fix: add `libart.so:libartbase.so:libdexfile.so:libprofile.so:libartpalette.so`
to `namespace.com_android_art.link.{default,system}.shared_libs`.  The second
lookup then reuses the already-running copy.

### 3. The boot image must be compiled by the runtime's own ART

The image used here had been compiled on the tablet, whose ART APEX is
API 37 (`NT_VERSION 0x25`), while the GSI runtime is API 36 (`0x24`).  Images
from a different ART build load but corrupt the heap: right after the first
GC the runtime reports `Invalid monitor state ForwardingAddress` and
`Invalid state during hashcode ForwardingAddress`.  Swapping the runtime to
the tablet's API 37 libs is not an option either: they need `fmt::v12` from a
newer `libc++` than the GSI ships.

The image is now compiled on the host with the GSI's own `dex2oat64` under
`qemu-aarch64`, using a sysroot built from the GSI's APEX payloads, the
`libsilverprop.so` shim for `concurrent-copying=true`, and
`--dex-location` mapped to the guest paths:

```
qemu-aarch64 -L <sysroot> -E LD_PRELOAD=libsilverprop.so:libsilverlog.so \
  <sysroot>/visual/system/bin/linker64 <sysroot>/apex/com.android.art/bin/dex2oat64 \
  --image=out/boot.art --base=0x60000000 --oat-file=out/boot.oat \
  --dex-file=... --dex-location=... (15 boot jars) \
  --instruction-set=arm64 --compiler-filter=speed --android-root=/system
```

Output lands in `silver-artifacts/gsi-boot36/`; it is installed into both
`/system/framework/arm64/` and `/system/framework/arm64/arm64/`, and
`/apex/apex-info-list.xml` must describe the same (empty) APEX state the
compiler saw.

### 4. Property shim and `set*id`

`libsilverprop.so` now answers its fixed init properties and falls back to
`/system/build.prop` (raw `openat`/`read`/`close`, freestanding).  The hardcoded
`ro.build.version.sdk_full` is `36.1` (not `36.0.0`; `Build.VERSION` parses it
as major.minor) and `ro.zygote.disable_gl_preload=1` keeps zygote from
`LOG(FATAL)`-ing in `libEGL` when QEMU has no EGL driver.  The Linux ABI now
accepts `setregid/setreuid/setresuid/setresgid/setuid/setgid/setfsuid/setfsgid/
setgroups` and reports root from `getresuid/getresgid/getgroups`, which unblocks
Zygote's drop-root around `preloadClasses`.

### Remaining blocker: CC GC vs the read barrier

After a matching API 36 image and a complete class path, preload and
`gcAndFinalize` still end with `Invalid monitor state ForwardingAddress`
(monitor.cc) and `Invalid state during hashcode ForwardingAddress`
(object.cc).  The object's lock word holds a forwarding address while the
runtime considers itself outside a moving collection.  `-Xgc:MS`, `-Xgc:SS`
and `-Xgc:CMC` are all ignored (the boot image is concurrent-copying, and the
user build keeps `CollectorTypeCC`), so the GC cannot be switched off from the
command line.  This now looks like an interaction between ART's
concurrent-copying/read-barrier machinery and the kernel (thread suspension,
signal frames, or the GC's fixed mappings), not a missing class, jar or
property.

## Past preload: zygote fork path (2026-12-13)

With preload complete, the next wall was `ZygoteHooks.gcAndFinalize()`:

```
System.gc(); runtime.runFinalizationSync(); cleanLocaleCaches(); System.gc();
```

The first explicit GC completes (`Explicit concurrent copying GC ...`), then
ART reads a stale reference and `Monitor::Install` hits a lock word that is
already a forwarding address:

```
Invalid monitor state ForwardingAddress
```

This is the concurrent-copying read-barrier interaction described above; no
command-line flag changes it (a user build always forces `CollectorTypeCC`).
For bring-up the explicit GCs are skipped with `-XX:+DisableExplicitGC`, which
lets zygote continue. **This is a workaround, not a fix**: the first
allocation-triggered GC will still exercise the same path.

Everything after `gcAndFinalize` needed a few more Linux-ABI services. None of
them puts Android policy into the kernel; they only make the calls succeed or
report the state the runtime expects to read:

1. **`unshare(CLONE_NEWNS)` and the MS_SLAVE root remount.** There is one mount
   namespace, so both are accepted as no-ops. A missing `unshare` makes Zygote
   call `RuntimeAbort("Failed to unshare()")` in `UnmountStorageOnInit`.
2. **`capget`/`capset`.** The personality has no Linux capability sets (uid 0
   is implicit), so `capget` reports an empty set and `capset` succeeds.
   `ZygoteInit.forkSystemServer` aborts on `Failed to capget()` otherwise.
3. **`/proc/<tgid>/task/<tid>/stat`.** ART's `GetOsThreadStat` reads exactly
   this path, and `Runtime::PreZygoteFork` polls field 20 (`num_threads`) until
   the process is single-threaded. The procfs node is generated on read with
   the real live-task count; without it ART hits
   `Check failed: bytes_read != 0u` before the fork.
4. **The zygote sockets.** `Zygote.createManagedSocketFromInitSocket` expects
   `ANDROID_SOCKET_zygote`/`ANDROID_SOCKET_usap_pool_primary` to name an
   already-bound AF_UNIX socket, and calls `listen()` on it. There is no init
   to create them, so a freestanding EL0 helper (`os/scripts/android/`
   `zygote-socket.c`) creates two abstract sockets, parks them on fds 3 and 4,
   and re-execs `/system/bin/sh` with the kernel-provided `linuxrun`
   environment (which carries `LD_PRELOAD`, `BOOTCLASSPATH`, `ANDROID_*`).
   The shell script exports the fd numbers plus
   `SYSTEMSERVERCLASSPATH=/system/framework/services.jar`, then execs
   `app_process64 ... --zygote --start-system-server`.

The signal path was also made faithful enough for ART's fault manager:
`uc_mcontext.fault_address` is now written alongside `siginfo.si_addr` (ARM64
ART reads the former), and `process_vm_readv`/`process_vm_writev`, `prctl`
thread names and a frame-pointer backtrace on `exit`/`SIGABRT` were added for
diagnostics. The far=0 faults in `boot.oat`/`boot-core-libart.oat` are the
normal implicit suspend checks (`ldr x21, [x21]`), not crashes.

## system_server and the EL0 binder broker (2026-12-13)

The direct (non-zygote) launch reaches Android's system_server:

```
app_process64 -Ximage:... -classpath /system/framework/services.jar \
    /system/bin com.android.server.SystemServer
```

It gets through `SystemServer.main`, `SystemServerInitThreadPool`, `SystemConfig`
and `createSystemContext`, then fails on the first service lookup. The fork
path is separate and still hits the CC-GC monitor corruption described above;
for bring-up the direct path is the useful one.

### Real kernel bugs found on the way

1. **`rt_sigsuspend` was missing.** mksh waits for a foreground child by
   blocking SIGCHLD and calling `sigsuspend`; ENOSYS made it spin forever, so
   `shell & sleep 1; exec ...` never reached the exec. The implementation now
   sleeps until a deliverable signal is pending, consumes default-ignored
   signals (SIGCHLD), and returns EINTR.
2. **The waking signal still has to run.** mksh restores its old mask (with
   SIGCHLD blocked) around `sigsuspend`; the handler must still execute. The
   signal table now carries a small `forced` mask so a handler that woke
   sigsuspend is delivered even though the restored mask blocks it.
3. **32-bit `pid_t` sign extension.** `wait4(-1)` arrives as
   `0x00000000FFFFFFFF` because AArch64 writes to `w0` zero the upper half.
   Reading it as `i64` made every `waitpid(-1)` return ECHILD; the syscall now
   truncates and sign-extends to `i32` first.

Together these fix the shell/`waitpid` path (`A -> wait4(child) -> B`).

### servicemanager

The AOSP `servicemanager` needs `/system/bin/bootstrap/linker64` (its PT_INTERP
is not `/system/bin/linker64`). It aborts on `selinux_status_open()` and then on
`getcon()`; a preloaded `libsilverselinux.so` reports a permissive status and a
valid-looking `u:r:su:s0` context. That is the EL0 equivalent of
`androidboot.selinux=permissive`; the kernel is not taught about SELinux.

### Binder broker

`binderd` is the EL0 broker behind `/dev/binder`. Two protocol fixes were
needed for libbinder clients:

- a write buffer may batch reference-count commands (BC_ACQUIRE/BC_INCREFS)
  with BC_TRANSACTION; the dispatcher now skips non-transaction commands
  instead of rejecting the whole buffer;
- `Parcel::writeInterfaceToken` prefixes the descriptor with a strict-mode
  word, so the interface-token parser tries offset 4 (real libbinder) before
  the probe layouts 0/8/12.

The reply to `IServiceManager.checkService2` was the next blocker: the client
received `BAD_TYPE` from `BinderProxy.transactNative` even for the negative
("no such service") reply. The exact layout came from dexdumping the GSI's own
`classes3.dex` (`framework.jar`), not from guessing:

- `IServiceManager$Stub$Proxy.checkService2` does `reply.readException()` then
  `reply.readTypedObject(Service.CREATOR)`;
- `Parcel.readTypedObject` reads a presence int (0 = null, non-zero = call
  `createFromParcel`);
- `Service.writeToParcel` writes the union tag (0 = `serviceWithMetadata`,
  1 = `accessor`) and then `writeTypedObject` for tag 0;
- `ServiceWithMetadata.writeToParcel` wraps itself in a **self-describing size
  word**: `int start = dataPosition(); writeInt(0); ... writeInt(dataPosition()
  - start)`. `readFromParcel` validates that size before reading the strong
  binder and `isLazyService`.

That size word was missing from the hand-built reply, so every following read
was shifted and `readStrongBinder` reported `BAD_TYPE`. A missing service must
still come back as a **non-null** `Service` with a null metadata binder (28
bytes: status, presence, tag 0, presence, size 8, null binder int32, isLazy),
because Java's `ServiceManager.getService` dereferences
`checkService2(name).getServiceWithMetadata()` without a null check.

The encoder now lives in one place (`write_service_reply`), and the
`ServiceManager::transact` path delegates to it so the two cannot drift.

### Null binders, looper reads and the offsets table (2026-12-13)

Three more wire-format details, all confirmed against the AIDL-generated code in
the GSI's own `framework.jar`:

- **A null strong binder is a full 24-byte `flat_binder_object`**, not an
  `int32 0` (that form only exists for RPC parcels). libbinder's `readObject`
  recognises it by `type == BINDER_TYPE_BINDER` with zero `binder`/`cookie`
  and consumes 24 bytes. Writing four zero bytes made every negative
  `checkService2` reply shift, which surfaced as
  `IllegalArgumentException` from `BinderProxy.transactNative` (libbinder maps
  `BAD_VALUE`/`BAD_TYPE` to that exception).
- **A read-only `BINDER_WRITE_READ` must block.** It is a looper thread waiting
  for the next transaction; returning `EAGAIN` makes libbinder abort the whole
  thread ("Driver returned error (WOULD_BLOCK)"). `wait_done_blocking` now
  sleeps until the broker completes the parked sequence or dies.
- **The write path must forward the offsets table.** `[command][transaction
  data][parcel][offsets]` — the kernel used to copy only the parcel, so a
  transaction carrying a binder object failed to decode. It now copies
  `data_size + offsets_size` bytes.

With these, system_server gets past `createSystemContext` and finishes
`ReadingSystemConfig` from `SystemServerInitThreadPool`; the first
`checkService2("display")`/`("activity")` returns a clean null `Service`.

### ashmem via memfd and the direct system_server class path (2026-12-13)

`SystemServer.run` creates `ApplicationSharedMemory` before it starts any
service. On this GSI that goes through libcutils' ashmem layer, which falls
back to `/dev/ashmem` unless `sys.use_memfd=1` and `ro.treble.enabled=1`.
There is no `/dev/ashmem` node here, so the create failed with ENOENT. Two
pieces fixed it:

- the property shim answers `ro.treble.enabled=true` and `sys.use_memfd=true`
  (the shim lives in the image at `/system/lib64/libsilverprop.so`; rebuild it
  with `scripts/bionic/build-silverprop.sh <out>` and install it with
  `kernel/scripts/sfs_inject.py`);
- the kernel reports `ASHMEM_GET_SIZE` on a memfd, which is the capability
  probe `has_memfd_support()` runs. Without it libcutils still chooses
  `/dev/ashmem`.

The direct launch also needs the **whole** system-server class path. Zygote is
what normally reads `SYSTEMSERVERCLASSPATH`; the direct `app_process` path goes
through `RuntimeInit`, which only receives ART's `-classpath` VM option, so
`bin/android-direct.sh` spells out

```
/system/framework/services.jar
/system/framework/com.android.location.provider.jar
/apex/com.android.art/javalib/service-art.jar
```

and exports the same list as `SYSTEMSERVERCLASSPATH`. `service-art.jar` is what
provides `com.android.server.art.ArtModuleServiceInitializer`.

ART derives odex names for jars loaded from an APEX through
`GetSystemExtRoot()`, which `CHECK`s that `/system_ext` (or `$SYSTEM_EXT_ROOT`)
exists. This image has no `/system_ext`, so the launcher sets
`SYSTEM_EXT_ROOT=/system`; the odex is only a cache hint and the runtime uses
the dex.

With that, `startBootstrapServices` runs through `ArtModuleServiceInitializer`,
`StartWatchdog`, `StartProtoLogConfigurationService` and `InitializeProtoLog`.
`IServiceManager.registerForNotifications` (code 7) now answers NO_EXCEPTION
so C++ clients waiting for a declared `apexservice` get a valid reply instead
of `FAILED_TRANSACTION`.

### /system_ext, duplicate permissions and empty service-manager arrays (2026-12-13)

ART needs `/system_ext` to exist for `GetSystemExtRoot()`. Pointing
`SYSTEM_EXT_ROOT=/system` satisfies the check but changes
`Environment.getSystemExtDirectory()` as well: `SystemConfig` then reads
`/system/etc/permissions` twice and aborts with

```
IllegalStateException: Duplicate permission definition for android.permission.BLUETOOTH_ADMIN
```

so the launcher creates an empty `/system_ext` with `toybox mkdir -p` and
leaves the variable unset.

`getServiceDebugInfo` (code 16) and `listServices` (code 6) now return an empty
typed array, and `registerForNotifications` (code 7) returns NO_EXCEPTION. The
Watchdog calls the first while collecting thread dumps; without an answer the
C++ client logs `FAILED BINDER TRANSACTION` and the dump path allocates much
more memory than the guest has. `QEMU_MEMORY` (default 1024M) can raise the
guest RAM for these runs.

### The binder stability word, 2 GiB DRAM and bootstrap services (2026-12-13)

`Parcel::finishFlattenBinder` appends a **stability int32 after every
flat_binder_object**. `finishUnflattenBinder` reads it and calls
`internal::Stability::setRepr`; a remote binder written with 0 fails with

```
libbinder.Stability: Can only set known stability, not 0.
libbinder.ServiceManagerCppClient: Failed to getService in waitForService
    for apexservice: Status(-129, EX_TRANSACTION_FAILED): 'BAD_TYPE: '
```

A remote handle is system stability (`0b001100` = 12); a null binder must be
UNDECLARED (0). `ServiceWithMetadata.writeToParcel` therefore really is
size 36: size word + 24-byte object + stability + `isLazyService`. With that
word the C++ client finally accepts a positive `getService2` reply.

The QEMU profile now maps 2 GiB of DRAM: system_server charges about 1 GiB of
frames by the time it starts bootstrap services, and with a 1 GiB window the
page fault fails (`lazyfail ... reason=alloc`). `kernel::init` installs a
second 1 GiB L2 table when `DRAM_SIZE` exceeds 1 GiB; run QEMU with
`QEMU_MEMORY=2048M` (the harness passes it through).

`ro.hw_timeout_multiplier=10` is set in the property shim: without it the
Watchdog's 60 s boot timeout fires while `SystemConfig` is still parsing XML,
and the thread-dump path allocates into the memory limit.

With those fixes system_server starts, in order:

```
ArtModuleServiceInitializer, StartWatchdog, StartProtoLogConfigurationService,
InitializeProtoLog, PlatformCompat, StartFileIntegrityService, StartInstaller,
DeviceIdentifiersPolicyService, StartFeatureFlagsService,
UriGrantsManagerService, StartPowerStatsService, StartIStatsService,
MemtrackProxyService
```

`getActiveApexInfos` now returns through the synthetic broker-owned
`apexservice`: the lookup returns handle 0, and `serve_local` recognises the
`android.apex.IApexService` interface token and answers every boot-time method
with an empty array/null. No apexd exists in the image, and
`ServiceManager.waitForService` otherwise blocks for the full watchdog
timeout.

### Remaining: local-binder refcounts

Registering the stats/memtrack services still fails:

```
Cannot register AIDL android.frameworks.stats.IStats/default: -129
Cannot register memtrack.proxy: -129
frameworks/native/libs/binder/ndk/include_cpp/android/binder_auto_utils.h:94:
    assertion "Race detected." failed
```

`binderd` parses and acknowledges the `addService` transactions, but a real
binder driver also refcounts the **local** BBinder the client passes:
`BC_ACQUIRE/BC_INCREFS` from a remote peer are translated into
`BR_ACQUIRE/BR_INCREFS` back to the owner. The broker currently drops every
refcount command, so the client's `SpAIBinder` can drop the last reference
while the registration is in flight and the wrapper trips the race assertion.
Implementing that ownership protocol is the next binder piece; it is EL0
work, the kernel still only carries bytes.

### Bootstrap services, and the ART heap wall (2026-12-13, later)

With the stability word and synthetic apexservice in place, system_server now
registers its services and reaches, in order:

```
StartServices, ArtModuleServiceInitializer, StartWatchdog,
StartProtoLogConfigurationService, InitializeProtoLog, PlatformCompat,
StartFileIntegrityService, StartInstaller, DeviceIdentifiersPolicyService,
StartFeatureFlagsService, UriGrantsManagerService, StartPowerStatsService,
StartIStatsService, MemtrackProxyService, StartAccessCheckingService,
StartActivityManager, StartDataLoaderManagerService, StartIncrementalService,
StartPowerManager
```

EL0 fixes that got it there:

- `binderd` decodes `addService` from the transaction's **offsets table**
  (`flat_binder_object` offset) and reads the name that ends exactly at that
  offset, instead of probing four guessed start offsets. It also keeps 256
  local nodes (previous 8 filled up after the first bootstrap services).
- The `Router` is a `static mut` (about 80 KiB) rather than a stack local, and
  the port queues grew (`MAX_PENDING` 64, `QSLOTS` 16, `QCAP` 4096,
  `MAX_AWAIT` 16). Before this the broker sometimes stopped replying after
  `addService` and the client died with `WOULD_BLOCK` after 20 s.
- Kernel port slots 8 -> 64.
- `getpriority(2)` must return the raw `20 - nice`; bionic subtracts it from
  20. Returning 0 made `Process.getThreadPriority` report 20 and AMS aborted
  with `Priority/niceness 20 is invalid`.
- `readlink("/proc/self/fd/N")` is answered before path resolution, and a
  memfd reports `/memfd:silver`. libcutils uses that target to recognise a
  memfd in `ashmem_set_prot_region`; without it `ApplicationSharedMemory` in
  AMS <init> fails with `Failed to ashmem_set_prot_region: No such file or
  directory`.
- `android-direct.sh` exports the `init.environ.rc` variables
  (`ANDROID_ROOT`, `ANDROID_DATA`, `ANDROID_ART_ROOT`, ...) and pre-creates
  the `/data` tree (`misc/installd`, `misc/user/0`, ...). installd then logs
  `installd firing up` and registers itself.
- Kernel DRAM is 3 GiB with three L2 tables, and the kernel heap is 128 MiB.
  A first server frame allocation died at ~1.75 GiB with 2 GiB of RAM.

### Missing server class in the shipped services.jar

`ActivityManagerService` references `com.android.server.PackageWatchdog`, but
that class is **not defined anywhere in the GSI** (checked all 886 jars/apks in
the stock image). The GSI is the released crDroid 12.12 vanilla build, and its
`services.jar` only carries a reference. A minimal `PackageWatchdog` stub with
the four referenced methods (`getInstance`, `notifyPackageFailure`,
`isRecoveryTriggeredReboot`, `startExplicitHealthCheck`, `dump`) was compiled
with `javac` + D8 and added to the image's `services.jar` as `classes4.dex`.
This is an image workaround, not a repo change; the same jar also references
`RollbackPackageHealthObserver`, `SdkSandboxManagerLocal` and the
`com.android.server.art.*` classes that are expected from `service-art.jar`.

### Remaining blocker: ART keeps committing memory

After `StartPowerManager` system_server enters `Installer` startup (waiting on
installd) and the ART runtime keeps growing: the fault dump shows a 24 GiB
anonymous lazy region with ~610k committed pages (2.4 GiB), plus repeated
1 GiB+256 KiB `PROT_READ|WRITE` mappings from one libart call site. Raising
DRAM from 2 to 3 GiB only moved the failure from 1.75 to 2.75 GiB of charged
frames (`lazyfail ... reason=alloc`), so the growth is not bounded by RAM.
`-Xmx1536m`/`-Xmx32m` and `-Xgc:MS` are accepted on the command line but the
runtime still reports `CollectorTypeCC` and reserves the same 8.25 GiB/2 GiB
address ranges, so the boot image's CC configuration wins; the heap limit is
not being applied. The kernel side is honest: every page is charged and freed
on munmap; the broker and VFS do not hold these frames.

> **Correction (same day):** the growth was not ART and `-Xmx` was not the
> issue. It was the broker's handle namespace; see the next section.

### The ART "heap wall" was the binder handle namespace (2026-12-13)

The 2.4 GiB of touched pages and the 24 GiB anonymous reservation were not an
ART heap at all. `binderd` handed broker-assigned nodes the first handle of
`0x4000_0000`. libbinder indexes `ProcessState::mHandleToObject` directly by
handle, so the first remote proxy a client received grew that vector to
`handle + 1` entries (16 GiB for `0x4000_0000`, doubled to the observed 24 GiB
reservation) and the growth copy touched ~2.4 GiB before the frame allocator
gave up. `-Xmx` was never involved; ART's own 1 GiB reservations are lazy and
stay mostly untouched.

The fix is one constant: broker handles start at **1**, like the kernel
driver's. Handle 0 stays the context manager (and the synthetic services).
With that, system_server walks the entire bootstrap chain in about 90 s with
no lazy-fault failures:

```
StartInstaller, DeviceIdentifiersPolicyService, StartFeatureFlagsService,
UriGrantsManagerService, StartPowerStatsService, StartIStatsService,
MemtrackProxyService, StartAccessCheckingService, StartActivityManager,
StartDataLoaderManagerService, StartIncrementalService, StartPowerManager
```

Two binder wire details found on the way:

- `IServiceManager` transaction codes are the AIDL method order:
  `getService` 1, `getService2` 2, `checkService` 3, `checkService2` 4,
  `addService` 5, `listServices` 6, `registerForNotifications` 7, ...,
  `getServiceDebugInfo` **16**. `reply_status()` takes a `BR_*` command, not
  an errno; a void AIDL reply is a plain OK status payload.
- A service lookup's parcel contains the servicemanager descriptor followed by
  the requested name. A synthetic HAL must only claim a transaction that
  carries its own interface token, otherwise a lookup named
  `android.system.suspend.ISystemSuspend/default` is itself swallowed by the
  HAL handler.

### The power HAL is the next missing native service

`PowerManagerService`'s JNI `getSuspendHal()` blocks in
`AServiceManager_waitForService("android.system.suspend.ISystemSuspend/default")`
and then asserts the result; without it the main thread never leaves
`StartPowerManager`. The image has no init and no suspend APEX, so `binderd`
now publishes that instance as a synthetic node (handle 0) and answers
`acquireWakeLock` with a binder object; `IWakeLock.release()` is one-way and
needs no reply. This is the same EL0-synthetic-service pattern as
`apexservice`, not a kernel change.

With the suspend HAL published, `PowerManagerService` completes and the boot
continues through `StartThermalManager`, `InitPowerManagement`,
`StartRecoverySystemService`, `StartLightsService`,
`StartDisplayOffloadService` and `StartDisplayManager`. The next blocker is
the display stack itself: `DisplayManagerService`'s constructor calls
`SurfaceControl.getCompositionColorSpaces()` / `getOverlaySupport()`, which go
through `SurfaceComposerClient` and block in
`AServiceManager_waitForService("SurfaceFlingerAIDL")`. `suspend_control` is
also absent, but its client uses a one-second wait and tolerates a null.

So the remaining wall is no longer memory or binder: it is that no
`SurfaceFlinger` (and no composer/allocator HAL) exists in this image. The
kernel already owns a DRM/KMS device backed by virtio-gpu and a linear
framebuffer; the missing pieces are the EL0 graphics stack (surfaceflinger,
libgui/libui, a gralloc and a composer HAL). Synthesizing `ISurfaceComposer`
would only move the wall to `WaitForDisplay`/the first frame, so the honest
next step is to bring up that stack, not to fake more of it.

### Synthetic ISurfaceComposer: DisplayManagerService starts (2026-12-13)

To get past the `SurfaceFlingerAIDL` wait without the real graphics stack,
`binderd` now publishes a broker-owned `SurfaceFlingerAIDL` node (descriptor
`android.gui.ISurfaceComposer`) and answers the calls DisplayManagerService
makes first, in AIDL C++ parcel encoding:

- `getCompositionPreference` (34), `getOverlaySupport` (70),
  `getBootDisplayModeSupport` (19), `getHdrOutputConversionSupport` (22)
- `getPhysicalDisplayIds` (6) and `getPhysicalDisplayToken` (7) for one
  synthetic 1280x800 display
- `getStaticDisplayInfo` (12), `getDynamicDisplayInfoFromId` (13),
  `getDesiredDisplayModeSpecs` (49)
- `createDisplayEventConnection` (2)

Result: `DisplayManagerService` starts (`onStart` + `onBootPhase(100)` run),
the default-display wait is reached, and the crash that follows is a new and
specific one. `LocalDisplayAdapter` creates a `DisplayEventReceiver`; a null
event connection leaves it with no `BitTube`, `DisplayEventDispatcher`
registers `NO_INIT` (-19) as a looper fd, and the kernel's epoll accepts that
negative fd and reports it readable. `handleEvent` then calls
`BitTube::read` on a null channel (`far=0xC`).

Two real holes are exposed, in order:

1. **binder fd transport.** The event receiver needs a `BitTube`: a
   `socketpair(2)` whose two ends are passed to the client as
   `BINDER_TYPE_FD` objects and installed in the receiving process. The
   kernel currently copies parcels as opaque bytes and libbinder uses
   `flat_binder_object.handle` directly as an fd number, so a fake handle is
   the best it can do. This needs: a native Silver syscall to create a
   socketpair for `binderd` (it is native, not a Linux personality), fd
   duplication between tasks (`linux_fd` already has the machinery for
   `SCM_RIGHTS`), and translation of `BINDER_TYPE_FD` objects in both
   directions of the binder shim.
2. Only then is faking a composer meaningful. A real SurfaceFlinger needs the
   same fd transport plus a composer/allocator HAL.

The epoll accepting a negative fd is a separate kernel correctness bug worth
fixing regardless.

### Binder fd transport, a default display, and PackageManagerService (2026-12-13)

The `BitTube` requirement forced the first binder *file descriptor* transport:

- Kernel: `SYS_SOCKETPAIR` (115, native EL0 syscall) creates a non-blocking
  `AF_UNIX` pair for `binderd`; `linux_fd::transfer(from, to, fd)` duplicates a
  descriptor between task tables (the same `Target`/rights machinery
  `SCM_RIGHTS` already uses). `binder_fixup_reply` now walks the reply's
  offsets table and translates `BINDER_TYPE_FD` objects from the broker into
  the caller, rewriting `handle` to the installed descriptor and setting the
  ownership cookie, exactly like the driver.
- The parcel object type is the **libbinder dialect** `0x66642a85`
  ('f','d','*',0x85), not the Linux uapi's `0x73622a66`. `binderd` already
  used 0x...85 tags for binder/handle objects; using the uapi tag made
  `Parcel::ipcSetDataReference` reject the whole object list.
- `binderd` now answers `createDisplayEventConnection` with a synthetic
  `IDisplayEventConnection`; `stealReceiveChannel` replies with a
  two-fd `BitTube` (receive/send socketpair ends) and keeps the peer ends
  open. With that, `DisplayEventDispatcher` gets a real, quiet fd and
  `LocalDisplayAdapter` registers a **1280x800 default display**.
- `IServiceManager.isDeclared` (9) answers false now, so
  `waitForDeclaredService` falls back instead of logging `FAILED_TRANSACTION`.

Then two image gaps surfaced in `PackageManagerService`:

- `com.android.permission.persistence.RuntimePermissionsPersistence` lives in
  `/apex/com.android.permission/javalib/service-permission.jar`, which the
  image never had (only the two framework jars). The real jar was extracted
  from the stock GSI's `system/apex/com.android.permission.capex`
  (`original_apex` -> `apex_payload.img`, ext2, mounted loop) and added to the
  image and to the launcher's `-classpath`/`SYSTEMSERVERCLASSPATH`.
- With it, PMS walks `createSubComponents`, `UserManagerService`,
  `SystemConfig`, `addSharedUsers`, `SELinuxMMAC`, `read user settings` and
  scans every app dir (all empty in this image).

One workaround is in the launcher: `-Xint`. In compiled mode the display
thread takes a null data abort inside `boot.oat` (same code offset every run)
right after the default display is added; the interpreter reaches
PackageManagerService. This is an ART/runtime question, not a binder one, and
is logged honestly as a workaround until it is understood.

### Image prerequisites for PackageManagerService

PMS cannot finish its constructor without these packages, taken from the stock
GSI (the image itself has no app dirs):

- `/system/priv-app/PackageInstaller/PackageInstaller.apk` (the unique package
  with the installer flag; without it: `There must be exactly one installer;
  found []`).
- `/system/priv-app/PermissionController/PermissionController.apk` (without
  it: `There must be exactly one permissions manager; found []`). The real
  file lives in `com.android.permission`'s APEX
  (`priv-app/PermissionController@.../PermissionController.apk`), extracted
  from the stock `com.android.permission.capex`.
- `/system/apex/com.android.permission/javalib/service-permission.jar` (the
  persistence classes; see above).

With the installer and permission controller present, PMS scans framework-res,
lineageos.platform-res and the two priv-app APKs, then moves on. The scan is
slow under the current `-Xint` workaround (~23 s/package).

### Binder parcels live in a receiver mapping, not the read buffer

`libbinder` initialises its incoming Parcel (`mIn`) with a 256-byte buffer and
reads parcels through `data.ptr.buffer`; the real driver keeps parcels in its
own mmap, so the 256-byte command buffer is enough. The emulation used to copy
the whole parcel into the read buffer, which worked for small service replies
but failed the first real PMS -> installd call: the transaction/reply is
~760 bytes, `binder_fixup_reply` could not fit it, and installd got
`NO_MEMORY` from `sendReply` (its binder thread then died and
`reconcileAppsData` hung forever).

`binder_fixup_reply` now copies only the command stream (72 bytes) into the
read buffer and places the parcel and its offsets in a fresh anonymous
mapping inside the receiving task, then points `data.ptr.buffer` /
`data.ptr.offsets` there. FD translation runs on that mapping. This is the
same split the driver makes and it fixed `reconcileAppsData` ("finished 4
packages" / deferred "finished 1 package").

### Required system packages PMS checks for

After reconcile, PMS's constructor hard-fails on missing required packages:

- `android.ext.services` -> `ExtServices-sminus.apk` from
  `com.android.extservices.capex`
- `android.ext.shared` shared library -> `ExtShared.apk` from
  `/system/app/ExtShared`
- the SDK sandbox package -> `SdkSandbox.apk`, which lives inside the
  **adservices** APEX (`com.android.adservices.capex` ->
  `apex_payload.img` -> `app/SdkSandbox@.../SdkSandbox.apk`), not in the
  system image and not in a `com.android.sdksandbox` APEX.

All three were added to the image as `priv-app/ExtServices`,
`app/ExtShared` and `app/SdkSandbox`.

### PackageManagerService constructor now completes

With the scratch-parcel fix and the three required packages, the PMS
constructor finishes. The boot log then moves through
`StartPackageManagerService` -> `PackageManagerTiming: setFirstBoot` ->
`reconcileAppsData` (5 packages, 1 deferred) and into core services:

- StartUserManagerService
- StartThemeEngineManagerService
- StartResourcesManagerService
- StartSensorPrivacyService
- StartBatteryService

`BatteryService` was the next fatal: `HealthServiceWrapper.create` first
tries the AIDL health HAL (`android.hardware.health.IHealth/default`) and
only falls back to HIDL. With no hwbinder/hwservicemanager in the guest the
HIDL fallback throws `NoSuchElementException: IHealth service instance
default isn't available`.

`binderd` now publishes a synthetic AIDL `IHealth` node. It stores the
`BBinder*` passed to `registerCallback`, and `update()` delivers a one-way
`IHealthInfoCallback.healthInfoChanged` transaction with a hand-built
`HealthInfo` payload (AIDL parcelables are size-prefixed; enums are
`@Backing(type="int")`, so four bytes each). This keeps the health path on
the regular binder transport and avoids implementing hwbinder for the whole
bring-up. The synthetic battery reports AC online, battery absent and level
100, which keeps `shouldShutdownLocked` from powering the guest off.

### Compiled ART: the crash is the implicit suspend check

Removing `-Xint` reaches the display stack in ~2 minutes and then faults at
`ldr x21, [x21]` with `far=0`, `x21=0` inside `java.util.ArrayList.grow`
(boot.oat offset resolved through the `.gnu_debugdata` symbol table). Per
ART's disassembly guide, `x21` is the implicit suspend-check register: it
normally points to a word containing a pointer to itself, and the GC
"poisons" that word to null. The following `ldr x21,[x21]` is *supposed* to
fault; ART's SIGSEGV handler recognises the instruction and suspends the
thread.

So this is not heap corruption: the kernel delivers SIGSEGV, but the run
dies shortly after instead of suspending and resuming. The signal frame
publishes `si_addr`, `si_code` and all registers, so the remaining
suspects are the suspend/resume path (the handler must rewrite `x21` in
`uc_mcontext` and have `rt_sigreturn` apply it) or the GC actually being in
a marking phase at that point. `-Xint` remains the bring-up mode until
that is understood; the interpreter is correct, just ~5x slower.

### startOtherServices: the blockers found after PMS

After the PMS constructor the boot walks into `startOtherServices` and hits,
in order:

- **BatteryService -> IHealth.** The framework tries the AIDL HAL first
  (`android.hardware.health.IHealth/default`) and only then HIDL. `binderd`
  publishes a synthetic AIDL node. `ServiceManager.waitForDeclaredService()`
  is `isDeclared(name) ? waitForService(name) : null`, so `isDeclared` must
  answer *true* for every synthetic node; the old blanket `false` silently
  hid the HAL and forced the HIDL path.
- **WebViewUpdateService.** This crDroid build's
  `WebViewUpdateServiceImpl2.<init>` requires `com.android.webview` to be
  actually installed (`PackageManager.getPackageInfo`), not just listed in
  `config_webview_packages`. The stock GSI keeps the APK under
  `/system/system_ext/priv-app`, so the bring-up image was missing it.
- **Missing server classes.** `RollbackManagerServiceImpl` instantiates
  `RollbackPackageHealthObserver`, and `SystemServer` starts
  `deviceconfig.DeviceConfigInit$Lifecycle` by name; neither is in this
  `services.jar`. Both are stubbed as smali in `framework/rollback-stub.jar`
  (the observer implements `PackageWatchdog.PackageHealthObserver`, which the
  image's patched `services.jar` defines).
- **LineageOS platform jar.** `org.lineageos.platform.jar` must be on the
  system-server classpath (`LineageActivityManager` et al.).
- **HintManagerService** parses `ro.vendor.api_level` with an empty default
  and `Integer.parseInt("")` throws. The property lives in `build.prop`
  (`202504`); the `libsilverprop.so` shim reads it for unknown keys.
- **SettingsProvider / LineageSettingsProvider.** Both declare
  `android:process="system"`, so they run inside system_server and do not
  need zygote. They are in the image now, plus
  `etc/permissions/LineageSettingsProvider.xml`.
- **uid is 1000 now.** With a root uid every local binder call looked like a
  "Non-system caller" (`PackageManager.getSetupWizardPackageName`) and
  SettingsProvider died in `onCreate`. The Linux personality reports
  uid/gid 1000 (`system`), matching what system_server is on a device.
- **SQLite WAL needs record locks.** `PRAGMA journal_mode` failed with
  `SQLITE_IOERR_LOCK`; `fcntl(F_SETLK/F_OFD_SETLK)` now succeeds and
  `F_GETLK` reports `F_UNLCK` (single-instance guest, nothing to serialize).
- **InputFlinger requires CAP_BLOCK_SUSPEND.** `EventHub` calls
  `capget(2)` and aborts unless capability 36 is effective; `capget` now
  reports the full set.
- **netd.** `NetworkManagementService` blocks forever in
  `waitForService("network_management")`; `binderd` publishes both
  `network_management` and `netd` with the `android.net.INetd` descriptor.
- **SurfaceFlinger client.** `createConnection` is transaction 3
  (`bootFinished`=1, `createDisplayEventConnection`=2). AIDL *return*
  parcelables are `readParcelable`/`writeData`: a non-null flag word, then
  the size-prefixed body; binder objects are followed by a stability int32
  and strings are padded to 4 bytes. Getting any of these wrong shows up as
  `BAD_TYPE`, `NOT_ENOUGH_DATA`, or a silent wait.
- **fd limit.** `MAX_FDS`/`RLIMIT_NOFILE` 256 -> 4096; system_server easily
  keeps a few hundred descriptors and started aborting in nativeloader.

### After WindowManagerService: idmap, SurfaceFlinger alias, /dev/input (2026-12-14)

Once `SetWindowManagerService` is passed the next waits are plain
`waitForService` lookups:

- **`idmap`.** `OverlayManagerService`'s `IdmapManager` waits for
  `android.os.IIdmap2` because there is no `idmap2d`. `binderd` now publishes
  an `idmap` node (transaction ids taken from the GSI's own
  `IIdmap2$Stub`: 1 `getIdmapPath`, 2 `removeIdmap`, 3 `verifyIdmap`,
  4 `createIdmap`, ...); paths return an empty string and the boolean
  operations return `false`, so overlay handling degrades cleanly.
- **`SurfaceFlinger` (legacy alias).** `libgui`'s `ComposerServiceAIDL`
  still asks for the *legacy* service name `SurfaceFlinger`, while the
  broker had only published the AIDL name. Both names now point at the
  synthetic `android.gui.ISurfaceComposer`, otherwise
  `WindowManagerService` parks in `waitForService("SurfaceFlinger")`
  immediately after `setWindowManager`.
- **`/dev/input` must exist.** `SystemServerInitThreadPool` runs
  `StartHidlServices`, which walks `/dev/input` with
  `std::filesystem::directory_iterator`. With no `virtio-input` device the
  path fell through the fd-open logic to the read-prefix check and returned
  `EACCES`; libc++ throws
  `std::__fs::filesystem::filesystem_error`, the worker thread dies and
  `libc++abi` aborts the process. `/dev/input` is now always a directory
  (possibly empty).

**Standalone APEX jars and `SystemServerClassLoaderFactory`.** After the
input/HIDL threads come up, `SystemServer.startOtherServices()` calls
`startServiceFromJar` for jars such as
`/apex/com.android.bt/javalib/service-bluetooth.jar`, the connectivity
initializer, statsd and scheduling. On a device these loaders are created
by Zygote's fork path (`Zygote.nativeForkSystemServer` ->
`ZygoteInit.prefetchStandaloneSystemServerJars`, fed by the
`STANDALONE_SYSTEMSERVER_JARS` environment variable that init exports).
A direct (non-zygote) launch never runs that prefetch, so
`allowClassLoaderCreation()` rejects every `/apex/` path and the main
thread dies with:

```
java.lang.RuntimeException: Creating a ClassLoader from
/apex/com.android.bt/javalib/service-bluetooth.jar is not allowed.
    at SystemServerClassLoaderFactory.getOrCreateClassLoader
    at SystemServiceManager.startServiceFromJar
    at SystemServer.startOtherServices
```

The check has exactly one escape hatch: `ZygoteInit.shouldProfileSystemServer()`.
That reads `dalvik.vm.profilesystemserver` (or
`persist.device_config.runtime_native_boot.profilesystemserver`). The
freestanding property shim now reports it as `true`, so the runtime creates
the loaders on demand. Interpreter mode is used anyway (`-Xint`), so the
missing AOT prefetch costs nothing. The proper alternative is to launch via
a real zygote and export `STANDALONE_SYSTEMSERVER_JARS`.

**The image was missing the APEX `service-*.jar` files.** Creating the
classloader then produced an empty `DexPathList` and
`ClassNotFoundException: com.android.server.bluetooth.BluetoothService`.
The SFS image only carried each APEX's `framework-*.jar`; the companion
`service-*.jar` payloads were never extracted. The `.capex` files under
`/system/apex` do contain them (`apex_payload.img` -> `/javalib`), so the
following were pulled from the matching crDroid build and injected at the
image-level path that `/apex/<name>/...` maps to:

```
com.android.bt/javalib/service-bluetooth.jar
com.android.scheduling/javalib/service-scheduling.jar
com.android.tethering/javalib/service-connectivity.jar
com.android.profiling/javalib/service-profiling.jar
com.android.wifi/javalib/service-wifi.jar
com.android.uwb/javalib/service-ranging.jar
com.android.uwb/javalib/service-uwb.jar
```

`com.android.devicelock` has no `.capex` in this build; it is only started
when the device-lock feature is present.

**Bluetooth without hardware.** With `service-bluetooth.jar` present the
constructor then failed with `IllegalStateException: No service can handle
intent Intent { act=android.bluetooth.IAdapter }` (the stack wants a real
BT HAL). The image's `etc/permissions/android.hardware.bluetooth.xml` was
removed, so `SystemServer` logs "No Bluetooth Service (Bluetooth Hardware
Not Present)" and skips the stack. QEMU has no BT controller, so this is
the honest configuration.

**Boot dexopt needs `artd`.** `startOtherServices` reaches
`UpdatePackagesIfNeeded` -> `ArtManagerLocal.onBoot("first-boot")`, logs
`PackageManager: Starting boot dexopt for reason first-boot`, pauses the
main-thread watchdog for `dexopt`, and then blocks in
`waitForService("artd")`. `artd` is a disabled, oneshot lazy init service
(`/apex/com.android.art/etc/init.rc`); there is no init here to start it on
demand. `android-direct.sh` now launches
`/apex/com.android.art/bin/artd &` before `app_process64`.

Side threads meanwhile keep retrying missing native daemons —
`vold`, `storaged`, `media.camera`, `lmkd` — these are logged as
`waitForService` misses but do not block the main thread at this stage.

**Running `artd` outside `/system`.** The binary under
`/apex/com.android.art/bin` is not matched by any `dir.*` section of the
linker configuration, and the template in `/system/etc/ld.config.txt` still
contains `${LIB}` placeholders that only `linkerconfig` (an init service)
expands. There is no `/linkerconfig/ld.config.txt` here, so the dynamic
linker falls back to plain `LD_LIBRARY_PATH` resolution: `libc.so` and
`libart.so` were found, then `libstatspull.so` was not. The kernel already
builds a fixed `LD_LIBRARY_PATH` for every ELF exec (`/system/lib64` plus
several APEX dirs); it now also carries the runtime APEX `bionic` dir and
the other APEX `lib64` dirs that system_server/ART can dlopen from
(statsd, conscrypt, tethering, permission, media, wifi, uwb, scheduling,
profiling, adbd, tzdata, mediaprovider). Injecting an expanded
`/linkerconfig/ld.config.txt` did not change the outcome, so this is the
search path that actually applies.

With that, `artd` links and starts (it stays silent until a client calls
it; ART Service then drives boot dexopt).

**`artd` is a lazy AIDL service.** After the linker fix `artd` started,
registered itself, then exited with status 1 right after

```
libbinder.AidlLazyServiceRegistrar: Failed to add client callback for service artd
    (Status(-129, EX_TRANSACTION_FAILED): 'FAILED_TRANSACTION: ')
Unable to start artd: ...
```

`AidlLazyServiceRegistrar` follows `addService` with
`IServiceManager.registerClientCallback` (transaction 14) and
`tryUnregisterService` (15). The broker only knew `registerForNotifications`
(7), so the unknown call produced a driver-level failed reply and artd
aborted. All four void calls (7, 8, 14, 15) now answer `NO_EXCEPTION`;
lifetime callbacks are not modelled yet, which only means lazy services
never learn their client count and simply stay up.

**Boot dexopt is skipped deliberately.** With `artd` alive, ART Service
really dexopts packages (`ArtService: Dexopt result: ... compilerFilter=verify`),
run by `dex2oat` under a single emulated CPU. A few packages took most of a
25-minute run. Since this bring-up executes only with `-Xint`, the compiled
artifacts would never be used, so the property shim reports
`pm.dexopt.first-boot=skip` (also boot-after-ota, boot-after-mainline-update
and bg-dexopt). `skip` is `DexoptParams.COMPILER_FILTER_NOOP`: a valid ART
Service filter that means "do not run dex2oat". This is an emulator
bring-up choice, not a device configuration.

Even with `pm.dexopt.first-boot=skip` the main thread still parked inside
`libart.so` (+0x40b954, a monitor/condition wait) after
`ArtService: Dexopting 8 packages with reason=first-boot`, with the
watchdog paused for `dexopt`. Rather than chase the ART Service/artd
handshake further, `DexOptHelper.performPackageDexOptUpgradeIfNeeded` in
`services.jar` (`classes2.dex`) is stubbed to `return-void` during
bring-up. That removes the only caller of `ArtManagerLocal.onBoot`; the
image's other service patches live in `classes4.dex`, which the rebuild
preserves.

**Re-zipped `services.jar` must stay 4-byte zipaligned.** Rebuilding the
jar with `ZIP_DEFLATED` produced
`Can't mmap dex file /system/framework/services.jar!classesN.dex directly;
please zipalign to 4 bytes. Falling back to extract` for every class load,
which made the interpreter boot several times slower. The patched jar is
now written with all entries stored uncompressed and each local entry
padded so the dex data starts on a 4-byte boundary.

**AudioService and the health callback.** With input and connectivity up,
`startOtherServices` blocks in `StartAudioService`: no `audioserver`, so
`AudioSystem::getService` waits forever (`media.audio_flinger` miss) and
the watchdog eventually kills the system process. During bring-up
`com.android.server.audio.AudioService$Lifecycle` is shadowed by
`audio-stub.jar` placed before `services.jar` (empty `SystemService`
lifecycle). Clients still bind `IAudioService`, so the broker publishes a
synthetic `audio` node that answers calls as void success.

Separately, `JobSchedulerService`'s constructor NPE'd on
`BatteryService$LocalService.getBatteryLevel()`: the synthetic health HAL
cannot deliver its one-way `healthInfoChanged` callback into the right
binder thread, so BatteryService's `mHealthInfo` stays null. The two
`LocalService` getters (`getBatteryLevel`, `isPowered`) now return 100 /
true, which is what JobScheduler needs at boot.

**`IServiceManager.getDeclaredInstances` must answer.** AuthService's
fingerprint registration calls `ServiceManager.getDeclaredInstances(...)`;
the broker had no handler, sent no reply, and the client threw
`DeadObjectException` (printed as DeadSystemException), killing
`AuthService.onStart`. Transactions 10 (`getDeclaredInstances`) and 12
(`getUpdatableNames`) now reply with an empty typed array, 11
(`updatableViaApex`) with a null string and 13 (`getConnectionInfo`) with
a null parcelable.

**`StatsPullAtomService` and `StatsCompanion` are shadowed.** With no
statsd daemon and no HALs, the JNI native pullers install a binder/death
listener whose state change aborts with
`stack corruption detected (-fstack-protector)` in `libandroid_servers`
(`Listener::onStateChanged`), killing the system process from a background
thread. Both classes are stubbed empty in `audio-stub.jar` (now a general
service-stub jar); stats are not needed for the display bring-up.

**Gatekeeper and biometrics.** BiometricService's injector requires a
non-null `android.service.gatekeeper.IGateKeeperService` (it throws
`Gatekeeper service not available`). The broker publishes that node;
transaction 4 `getSecureUserId` answers 0 and the void enrollment calls
are no-ops. No biometric hardware exists in this guest.

**No apexd, so APEX apps are not scanned.** The image's
`apex-info-list.xml` is an empty `<apex-info-list/>`; PMS only scans APK
paths it learns from that list, so anything under `/apex/<name>/priv-app`
is invisible. `android.net.connectivity...DeviceConfigUtils` looks for the
resource package by querying activity resolvers and then *discards* every
result whose `ApplicationInfo.sourceDir` does not start with
`/apex/com.android.tethering/`, so a plain `/system/priv-app` install is
rejected too. For bring-up the predicate in
`service-connectivity.jar` is patched to keep all results and
`ServiceConnectivityResources.apk` is installed as a normal system
priv-app. The `.capex` copy at the apex path is kept for when apexd can
populate the list.

**`storaged` and `com.android.connectivity.resources`.** With `vold`
present, `StorageManagerService` proceeds to `connectStoraged` (synthetic
`android.os.IStoraged` answers `getRecentPerf` with 0) and
`ConnectivityServiceInitializer` throws
`IllegalStateException: No connectivity resource package found`. That
resource APK lives inside the tethering APEX
(`/priv-app/ServiceConnectivityResources@.../ServiceConnectivityResources.apk`);
it is injected as a normal system priv-app.

**`vold` is required even without storage management.** After fstrim,
`StorageManagerService.needsCheckpoint()` dereferenced a null `IVold` and
the system process died with an NPE. The broker now publishes a synthetic
`vold` (`android.os.IVold`): checkpoint/encryption queries answer `false`,
sizes answer zero, mutating calls are void no-ops. `storaged` remains
absent; its lookups only affect uid I/O stats.

**Task-table / kernel-stack ceiling.** Later in the boot a thread failed
with `java.lang.OutOfMemoryError: pthread_create (1040KB stack) failed:
Try again`. That is `clone` returning `EAGAIN`, not a Java heap problem:
the guarded kernel stack arena was a single 2 MiB block, i.e. 102 slots,
and `MAX_TASKS` was 256. `system_server` plus its binder pools, `artd`,
`installd` and the shell crossed 102 live tasks. The arena now grows by
2 MiB blocks on demand (up to 4 blocks / 408 slots) and `MAX_TASKS` is
384, so thread creation keeps working past the previous ceiling.

`ax_sandbox` lookups in the serial log (`MISS s=11 ax_sandbox`) are NOT a
blocker: `SystemServiceRegistry$65` calls the non-blocking
`ServiceManager.getService("ax_sandbox")` and returns `null` when absent.
It is crDroid's app-lock manager, probed on every activity resolve.

Missing aconfig packages (`Failed to load aconfig package
com.android.graphics.surfaceflinger.flags`, ...) are also non-fatal: the
`AconfigFlags` cache logs the exception and falls back to the compiled
defaults.

Current end state: `StartWindowManagerService` and `SetWindowManagerService`
are reached; the main thread then blocks while creating the display
hierarchy (`WindowManagerService.setWindowManager` -> `DisplayContent`).
Java stack dumps on SIGQUIT do not land because there is no tombstoned, so
the next diagnostic is a way to dump the blocked thread (tombstoned stub,
or a kernel "task blocked too long" backtrace).

SMP: `-smp 6` is the default now (`qemu-android.py`, `QEMU_SMP=6`; the host has 12 threads). An
earlier kernel revision hit a lazy-mapping race (`Task killed: Page Fault`,
`WATCHDOG: CPU0 stalled`) early in system_server; with the current fault
path (BKL around `cow_fault`, 384-task table, growing kernel-stack arena)
system_server enters and the service list proceeds on four vCPUs. Single
vCPU is kept only as a fallback when bisecting an SMP-only fault.

### Where the display path stops

With the kernel `SYSDUMP` diagnostic (the timer IRQ prints task 11's saved
EL0 frame every ~30 s; SIGQUIT cannot interrupt a blocked syscall here) the
WindowManager stall is now identified:

```
SYSDUMP id=11 name=main x8=98 (futex) ...
  bt1 libc.so   +0x30bb0
  bt2 libbinder.so
  bt3 libbinder.so
  bt4 libbinder.so
  bt5 libgui.so (Surface::dequeueBuffer path)
```

So `system_server` is not waiting for a binder reply: it is blocked on a
condition variable in the graphics buffer path (`Surface::dequeueBuffer` ->
libbinder condition wait). The synthetic SurfaceFlinger creates layer tokens
but never consumes/recycles buffers, so the first real BufferQueue dequeue
waits forever. This is the same wall as "no real composer/allocator HAL",
now observed at the WindowManager stage rather than at boot.

Going further requires one of: a software composer/allocator that actually
returns buffers, a much deeper fake BLASTBufferQueue, or a WMS path that
does not touch buffers during early boot. The kernel/userland bring-up up to
`SetWindowManagerService` is otherwise clean.

## Zygote sockets, the boot image and the font deadlock (2026-12-14)

**The zygote now runs.** `Zygote` expects init to create
`/dev/socket/zygote` and `/dev/socket/usap_pool_primary` and to pass their
descriptors in `ANDROID_SOCKET_zygote` /
`ANDROID_SOCKET_usap_pool_primary`. This guest has no init, so
`scripts/bionic/zygote-launcher.c` (built by
`scripts/bionic/build-zygote-launcher.sh`) creates both listening AF_UNIX
sockets, appends the two environment variables to the inherited environment
and `execve`s `app_process64`. The kernel matches filesystem AF_UNIX names by
bytes, so no socket node has to exist on disk.

Three details of `app_main`'s argument parsing matter:

1. All `-X...` options come first; the first non-option argument is the
   "parent dir" that `app_main` skips before it looks for `--zygote`. Without
   it, `--zygote` is consumed as a VM option, `zygote` stays false and the
   process prints the usage text.
2. `--nice-name=` must not be passed: once `app_main` stops at the first
   unknown `--` option it forwards the rest verbatim to `ZygoteInit`, which
   rejects `--nice-name`. `--zygote` already sets the `zygote64` nice name.
3. The boot image location is `/system/framework/boot.art`, not the file in
   the ISA subdirectory: ART inserts the ISA directory itself, so
   `-Ximage:/system/framework/arm64/boot.art` makes it open
   `/system/framework/arm64/arm64/boot.art` and fall back to imageless
   running (which then spends minutes compiling/verifying boot classes).

With those fixed the log shows the image loading in seconds and then:

```
log: Zygote: Accepting command socket connections
log: Zygote: Forked child process N
```

**`/system/fonts` was missing from the image.** `FontManagerService` loads
the preinstalled font map on `SystemServerInitThreadPool` and
`FontManagerService$Lifecycle.onBootPhase(480)` blocks on
`mServiceStarted.join()`. Without the font files `Typeface.create` hit a null
`sDefaultTypeface` and the init task threw `NullPointerException` before it
completed the future, so system_server deadlocked at `PHASE_LOCK_SETTINGS_READY`
with the main thread in `futex`. The 208 files from the crDroid image
(82 MiB under `system/fonts`) are now injected at `/fonts`. To make room,
the duplicate `/framework/arm64/arm64/` tree (167 MiB, an extraction mistake)
was deleted from the SFS image.

The USAP pool still refills every few seconds even though
`dalvik.vm.usap_pool_enabled=false` is hardcoded in the property shim; the
forks exit immediately. It is noise, not a blocker, and is on the cleanup
list.

**`statsmanager` is a synthetic broker service.** At
`PHASE_SYSTEM_SERVICES_READY` (500) `UriGrantsManagerService$Lifecycle`
registers pull-atom callbacks through `StatsManager`, which resolves
`IStatsManagerService` from `StatsServiceManager`'s
`getStatsManagerServiceRegisterer()` under the service name `statsmanager`
(not `stats`). The broker now publishes a node under that name; every call
answers OK, which is enough for the void registration callbacks. Without it
system_server died with a `NullPointerException` on a null
`IStatsManagerService` right at phase 500.

**The harness no longer scans the serial log for `EXIT: task=11`.** With six
vCPUs the kernel console interleaves arbitrary chunks, so exits of the
parallel package parser's helpers (`task=112`, `task=113`, ...) spliced into
that exact prefix and ended runs in the middle of package scanning. The
harness now only pumps serial until QEMU exits or `RUN_SECONDS` expires; use
the log to see the guest state.

### Phase 500 completion: oneway replies, battery getters, netlink

**Oneway binder replies corrupted the next call.** The broker answers every
request with `BR_TRANSACTION_COMPLETE` followed by `BR_REPLY`. libbinder's
oneway path (`waitForResponse(nullptr, nullptr)`) returns as soon as it sees
`BR_TRANSACTION_COMPLETE`, so the trailing `BR_REPLY` stayed in the calling
thread's `mIn` Parcel and was consumed as the reply to its next synchronous
call. That surfaced as a `ParcelFormatException: Not enough data` inside
`IServiceManager.checkService2` during phase 500 (BatteryStatsService's
`getSystemService`). The kernel reply fixup now returns only the leading
status command for oneway transactions.

**BatteryService.Localservice getters.** Phase 500 also reached
`PowerManagerService.systemReady()` -> `BatteryService$LocalService.getBatteryHealth()`
and NPE'd because `mHealthInfo` is still null (the synthetic health HAL's
one-way `healthInfoChanged` callback never reaches the service). Like the
earlier `getBatteryLevel`/`isPowered` patches, `getBatteryChargeCounter`,
`getBatteryFullCharge` and `getBatteryHealth` in the patched
`services.jar` now return constants (5,000,000 uAh / 5,000,000 uAh / 2
GOOD). services.jar is repacked with all `classes*.dex` STORED and 4-byte
aligned.

**AF_NETLINK connect is accepted.** `EthernetTracker` creates an
`AF_NETLINK/NETLINK_ROUTE` socket; the kernel's netlink stub handled
`socket`/`bind`/`send` but `connect` parsed the address as `sockaddr_un`
and returned `EAFNOSUPPORT`. The init thread then threw
`IllegalStateException: NetlinkMonitor must be running` and its uncaught
handler killed system_server. `linux_connect` now accepts netlink connects
as a no-op; the socket never reports events, which the tracker tolerates.

**Removed the `PackageWatchdog` stub from `services.jar`.** A previous
workaround added a tiny `classes4.dex` containing a fake
`PackageWatchdog` (and its `PackageHealthObserver` interface). Now that
`service-crashrecovery.jar` is on the classpath it provides the real
implementation (with `registerHealthObserver(Executor, PackageHealthObserver)`
and friends); the stub shadowed it and made `RescueParty` fail with
`NoSuchMethodError`. `services.jar` is repacked with only its three real
dex files.

**Bluetooth LE feature removed.** `android.hardware.bluetooth_le.xml` was the
remaining feature XML; SystemServer used it (via `rangingCsEnabled` + BLE) to
start `RangingService`, whose constructor calls
`UwbContext.getUwbOverlayApkPkgName()`. With no `UwbResources` APK in the GSI
that returns null and `createPackageContext(null, 0)` throws NPE inside
system_server. Removing the BLE feature XML stops UwB/Ranging service startup.

### HealthConnect: the APEX service jar was missing from the image

With BLE removed, phase 500 and `StartBootPhaseDeviceSpecificServicesReady`
now pass. The next fatal was `ClassNotFoundException:
com.android.server.healthconnect.HealthConnectManagerService` from
`SystemServer.startOtherServices` (line 3384). The image only carried the
healthfitness APEX's `framework-healthfitness.jar`; its payload also holds
`service-healthfitness.jar`, which defines the system service. Extracting it
from `apex_payload.img` and adding both jars to the system-server classpath
fixes the lookup. `android-direct.sh` is itself an image file
(`/system/bin/android-direct.sh`), so this also required re-injecting the
script after editing the repository copy.

A scan of every APEX payload's `/javalib` against the image found three more
service jars that are not in the image (`service-devicelock.jar`,
`service-rkp.jar`, `service-virtualization.jar`). Their services are
feature-gated and the current image does not advertise those features, so
they are intentionally not added yet.

### HealthConnect controller APK supplies the health permission definitions

With the service jar in place, phase 600 and
`ActivityManagerService.systemReady()` now run. AppOpsService then aborts
with `Missing permission definition for permission
"android.permission.health.READ_HEART_RATE" associated with app op 149`:
the health permissions are declared in the manifest of the healthfitness
APEX's `HealthConnectController.apk`, which was not in the image. The APK
was placed under `/system/priv-app/HealthConnectController` (the apex
wrapper directories are not scanned by PackageManager in this setup) together
with `HealthConnectBackupRestore.apk` and the apex's
`com.android.healthconnect.controller.xml` privapp whitelist under
`/system/etc/permissions`.

### Aconfig storage maps restore featureFlag-gated permissions

After the HealthConnect app fix the next AppOps failure was
`Missing permission definition for "android.permission.RANGING"` (app op
151), even though `framework-res.apk` declares it. The declaration carries
`android:featureFlag="android.permission.flags.ranging_permission_enabled"`;
`AconfigFlags` said `Using new flag storage` but could not mmap
`/metadata/aconfig/maps/*.package.map` or load the
`android.permission.flags` package, so every feature-flag-gated permission
was treated as absent. `aconfigd-system` normally populates `/metadata`,
which the kernel routes into the SFS image (`/metadata` ->
`/sfs/metadata`). The prebuilt aconfig maps from `/system/etc/aconfig` are
now copied into the image itself at:

- `metadata/aconfig/maps/system.package.map`
- `metadata/aconfig/maps/system.flag.map`
- `metadata/aconfig/boot/system.val`

With these files present `AconfigFlags` resolves `android.permission.flags`
and the feature-flag-gated definitions in framework-res are registered. (No
aconfigd binary is needed.) The remaining earlier workaround still applies:
HealthConnectController.apk supplies the health permissions and its manifest
declarations remain in `/system/priv-app/HealthConnectController`.

### ModuleMetadata APK for PackageManager module metadata

After the aconfig maps fixed the flagged permissions, AppOpsService cleared
and `ActivityManagerService.systemReady()` reached
`AppRestrictionController.initSystemModuleNames()`, which calls
`ModuleInfoProvider.getInstalledModules()`. That threw `Call to
getInstalledModules before metadata loaded` because
`ModuleInfoProvider.systemReady()` could not find the metadata package
`com.android.modulemetadata` (`Unable to discover metadata package`), whose
APK lives in the GSI's `/product/app/ModuleMetadata`. The 12 KB
`ModuleMetadata.apk` is now installed under `/system/app/ModuleMetadata`.

### BatteryService null mHealthInfo guard

`run208` passed ModuleInfoProvider and reached phase 550, where
`BatteryService.onBootPhase()` calls `updateBatteryWarningLevelLocked()`
and then `processValuesLocked()`. That method dereferences
`mHealthInfo.batteryStatus`, but the synthetic health HAL's one-way
`healthInfoChanged` callback never reaches the service, so `mHealthInfo` is
still null and system_server died with an NPE. The patched `services.jar`
now allocates a default `HealthInfo` at the start of `processValuesLocked`
(batteryLevel=100, batteryHealth=2) when the field is null, alongside the
earlier constant return values in `BatteryService$LocalService`.

### Zygote accepts AMS: SO_PEERCRED reports uid 1000

With the BatteryService guard, `run209` finished phase 550 and phase 600 and
reached `ActivityManagerService.systemReady()` far enough that AMS tried to
start the first app process (`com.android.permissioncontroller`). Zygote then
died with `ZygoteSecurityException: Only system UID is allowed to connect to
Zygote.` because `SO_PEERCRED` returned uid/gid 0 while the Linux
personality's `getuid()`/`getgid()` report Android's system uid 1000. The
kernel now reports uid/gid 1000 in `struct ucred` as well, so
`ZygoteConnection` accepts the system_server command-socket connection.

### App fork path: SO_RCVTIMEO and /data/misc/adb

`run210` got further: AMS asked zygote to fork the first app process, and
`ZygoteCommandBuffer::nativeForkRepeatedly` immediately aborted the zygote
with `Failed to retrieve session socket timeout`. The kernel's
`getsockopt(SOL_SOCKET)` only handled SO_TYPE/SO_ERROR/SO_SNDBUF/SO_RCVBUF/
SO_PROTOCOL/SO_PEERCRED; it now also returns a zero `struct timeval` for
SO_RCVTIMEO (20) and SO_SNDTIMEO (21).

Separately, `AdbService$Lifecycle` failed to start (`AdbDebuggingManager: ADB
data directory does not exist`), leaving `mAdbService` null and crashing
system_server in phase 550. `android-direct.sh` now creates `/data/misc/adb`
in its /data scaffold so `AdbDebuggingManager` can construct its key files.

### Infinite poll timeout for zygote fork loop

`run213` reached `Start proc 245:com.android.permissioncontroller/u0a1`
(the first app process launched through zygote's native fork loop) but then
zygote aborted with `ZygoteCommandBuffer.cpp:517: Poll returned with no
descriptors ready! Poll returned 0`. The kernel's `poll_loop` capped every
wait at 6000 ticks (~60 s) even when the caller passed a negative timeout
(block indefinitely), so the poller woke with 0 and zygote treated that as
fatal. Infinite polls now wait until a descriptor is ready or a real timeout
expires.

### SMP atomics, mremap, capability bounding set and storage scaffold

The first six-vCPU app launches exposed four independent kernel bugs:

- Software emulation of the ARMv8.1 LSE atomics ran its read-modify-write
  outside the BKL, so two vCPUs could interleave and corrupt userland locks
  and refcounts. All LSE emulation now runs under `BklGuard`.
- `mremap(MREMAP_FIXED)` split the destination range before reading its
  region indices; the split shifted the indices and moved/protected the
  wrong region, corrupting bionic's CFI shadow during `dlopen` (seen as
  `libstatssocket`/linker faults). The destination is unmapped first and
  the regions are recomputed.
- Zygote's app specialization walks the capability bounding set with
  `prctl(PR_CAPBSET_READ/DROP)` until `EINVAL`; the kernel returned 0 for
  every unknown option, so app processes spun forever. Both options are
  implemented with `CAP_LAST_CAP = 40` and `EINVAL` above it.
- Zygote's child path calls `fs_prepare_dir("/mnt/user/0", ...)`. With no
  init, the kernel now mounts ramfs at `/mnt` and `/storage`, includes them
  in `GLOBAL_PREFIXES`, `LINUX_WRITABLE_PREFIXES`, `linux_ram_path()` and
  `read_path_allowed()`, and treats them as writable/readable for Linux
  tasks. `debug_task_list()` also skips the stale `user_frame` of Zombie
  tasks so the bring-up diagnostic no longer causes a kernel panic.

## Roadmap after the 2026-12-14 service fixes

Status entering this phase: `SystemServer.startOtherServices` runs on six
vCPUs, `UpdatePackagesIfNeeded` is a no-op, and the loop has passed
AudioService, JobScheduler, BiometricService/AuthService, MediaSession and
the APEX service jars. It is now inside `onBootPhase(480)` (last logged
service: `ContextualSearchManagerService`) while background pollers keep
missing `tethering`, `media.camera`, `lmkd`.

### P0 - finish the Java boot without graphics

1. Inject the four still-missing APEX service jars (found by scanning every
   `.capex`): `service-appsearch.jar`, `service-configinfrastructure.jar`,
   `service-crashrecovery.jar`, `service-media-s.jar`; extend the
   `-classpath`/`SYSTEMSERVERCLASSPATH` list accordingly.
2. Find the service whose `onBootPhase(480)` blocks. The shell has no
   tombstoned/SIGQUIT, so identify it from the *next* missing timing entry
   and its service registration order; add a synthetic binder node (pattern
   used for vold/dnsresolver/gatekeeper) or shadow the class, as with
   AudioService.
3. Keep advancing 500 -> 550 -> 600 -> 1000. `startSystemUi` is the last
   step of `startOtherServices` and is wrapped in `reportWtf`, so a missing
   SystemUI package does not stop the boot; `ActivityManagerService` then
   reaches `systemReady` and the boot-completed broadcast.
4. Only then decide whether `tethering` deserves a stub: its misses come
   from a background `TetheringManager` poller, not the main thread.

### P1 - image completeness for apps

1. Inject `SystemUI.apk` and `Launcher3QuickStep.apk` under
   `/system/priv-app/...` with `com.android.systemui.xml`,
   `com.android.launcher3.xml` and the launcher privapp whitelist. Both
   APKs are already staged from the matching crDroid system image.
2. Generate a real `apex-info-list.xml` (name/path/version/isActive per
   APEX) so PMS scans APEX apps and the tethering/ConnectivityResources
   predicate patch can be dropped. Until then, keep the patched predicate.
3. WebView and the remaining privapp permissions may be needed by
   SystemUI/Launcher (WebView already required by WebViewUpdateService).

### P2 - zygote

The kernel now has what specialization needs: `setresuid`/`setresgid`/
`setgroups`/`setuid` are permissive no-ops (the personality reports uid
1000), `unshare(CLONE_NEWNS)` returns success without doing anything,
`prctl` is permissive and `capset` succeeds.

1. The primary zygote socket is *not* abstract: `ZygoteProcess` uses
   `LocalSocketAddress.Namespace.RESERVED` (`/dev/socket/zygote`), and
   `ZygoteServer` requires init-provided fds via
   `ANDROID_SOCKET_zygote` **and** `ANDROID_SOCKET_usap_pool_primary`.
   `scripts/bionic/zygote-launcher.c` builds those two listening sockets,
   appends the env vars to the inherited environment and execs
   `app_process64 -Xint -Xzygote -Ximage:... --zygote --enable-lazy-preload`.
   The kernel matches filesystem AF_UNIX names by bytes in its socket
   registry, so no socket file has to exist on disk.
2. Disable the USAP pool (`persist.device_config.runtime_native.usap_pool_enabled=false`)
   so the second socket/eventfd path is not required.
3. Verify a real fork (`am start` of a trivial activity package, or
   SystemUI) before blaming graphics. Failures show as `Zygote` errors in
   the serial log; the kernel's uid/fork paths are the first suspects.
4. `startSystemUi` uses `PackageManagerInternal.getSystemUiServiceComponent()`
   and `context.startServiceAsUser(..., SYSTEM)`; AMS then asks zygote for a
   new process.

### P3 - graphics

Our SFS image carries no `/system/bin/surfaceflinger`; the full system image
does, but a real SurfaceFlinger still needs an HWC/composer and a gralloc/
allocator HAL, none of which exist. The chosen path stays the synthetic
composer in `binderd`:

1. Extend `android.gui.ISurfaceComposer` with real BufferQueue semantics:
   `createConnection`/`createSurface` already exist; add
   `IGraphicBufferProducer.dequeueBuffer/queueBuffer/cancelBuffer/attachBuffer`
   backed by memfd/ashmem allocations, so `Surface::dequeueBuffer` in
   WindowManagerService returns instead of waiting on a condvar.
2. `WMS` then proceeds to screen on and window layout; `SystemUI` can connect
   to the synthetic composer, render into those buffers, and the pixels can
   be dumped for verification (no display device yet).
3. Only if the synthetic path gets too deep, consider extracting the real
   `surfaceflinger` and writing a minimal HWC/allocator pair; that is more
   work than the synthetic BufferQueue.

### P4 - UI and input

1. With SystemUI running in an app process, the next walls are binder
   permissions (signature/privapp), `SurfaceControl` transactions and
   `displayEventReceiver` vsync (synthetic node already exists).
2. Launcher visibility needs a HOME activity resolution, user unlock and a
   working `SurfaceFlinger` path; then the framebuffer can be captured from
   the synthetic composer for a first screenshot.

### P5 - cleanup

Remove `MISS`/`SYSDUMP` diagnostics once the boot is stable, keep SMP=6,
and document any remaining image-only workarounds (audio shadow, bionic
paths, vendor feature removals) next to the code that needs them.

## 2026-12-16: binder fidelity, native services, and first app attach

### Binder broker/runtime fixes

The synthetic binder bridge is now faithful enough for Java services and the
first app process to exchange binder objects, file descriptors and identities:

- Kernel-side parcels carry `(tgid << 32) | tid`; `binderd` routes
  `BR_TRANSACTION` by tgid and replies by the exact server thread id.
- Local nodes store the owner's weakref and `BBinder*`; outgoing binder
  objects are translated to handles, and `BR_INCREFS`/`BR_ACQUIRE` are
  delivered before publishing a node. The broker imports `BINDER_TYPE_FD`
  objects on write and translates them back on delivery into the receiver.
- Linux tasks store `uid`/`gid` set by `setresuid`/`setresgid` (inherited
  across fork/clone) and report them through `getuid`/`getresuid`; binder
  `sender_pid`/`sender_euid` are filled from the sender task.
- Synthetic POSIX ownership (`chown`/`fchown` per path, default 1000:1000)
  backs `stat`/`statx`; the xattr layer reports
  `u:object_r:system_data_file:s0`, accepts `setxattr`/`removexattr`, aliases
  `/data/user/0` to `/data/data`, and treats bind/tmpfs mounts and
  `/system/etc/init` mounts as harmless no-ops.
- The kernel port buffer is 64 KiB with 64 slots, blocking reads/waits and
  abandonment; `binder_fixup_reply` bump-allocates reply parcels from lazy
  16 MiB per-process arenas instead of leaking one `mmap` per reply.
- `/dev/socket/lmkd` has a kernel sink path, so `LmkdConnection` stops its
  reconnect loop when no lmkd daemon exists.

### Synthetic native services

`binderd` publishes synthetic nodes for `android.net.ITetheringConnector`,
`android.hardware.ICameraService` (no cameras), `android.media.IMediaPlayerService`,
`android.media.IAudioPolicyService` (`media.audio_policy`) and
`android.media.IAudioFlingerService` (`media.audio_flinger`). These are
required because native libraries (`libaudioclient`/`libandroid_servers`)
assert or stall when the services are absent, even though the Java audio stack
is shadowed.

`libsilverlog.so`'s `__android_log_assert` now calls `abort()`, matching
Android's noreturn contract. Previously it printed `log: fatal` and returned,
so compiled assertions fell through into the following stack-protector block
and were misreported as `stack corruption detected` (run240).

### run241: PermissionController attach and two remaining holes

Run241 removed the lmkd retry flood, passed phase 550 and started
`com.android.permissioncontroller` as PID 200; `bindApplication` succeeded
(`SharedMemory` no longer throws). Two defects then blocked the app:

1. **ExternalCaptureStateTracker reconnect loop.** Every synthetic
   `media.audio_policy` binder death notification made
   `ExternalCaptureStateTracker.binderDied()` log `Audio policy service died`
   and release its semaphore, so `run()` called native `connect()` again in a
   tight loop (~1700 log lines in 10 minutes, heavily slowing serial). The
   image's `services.jar` (`classes2.dex`) is patched so `binderDied()V` is a
   single `return-void`; the thread now parks after its first connect instead
   of flooding the console. This is an image-side workaround, like the other
   shadowed audio classes.
2. **`/proc/<pid>` only existed for `self`/`1`.** `ContentProviderHelper`
   checks `isProcessAliveLocked()` by reading `/proc/<pid>/stat` and then
   `Process.getUidForPid()`, which reads `Uid:` from `/proc/<pid>/status`.
   Reading `/proc/11/status` from system_server failed, so system_server
   decided SettingsProvider's process was dead, logged
   `Existing provider ... is crashing; detaching` and parked in provider
   startup; PermissionController then failed to complete startup and the
   watchdog killed system_server. The kernel's Linux procfs now synthesizes
   `/proc/<pid>/{stat,status,cmdline,comm}` and
   `/proc/<tgid>/task/<tid>/stat` for any live Linux task id from the
   scheduler table, with real state, tgid, ppid, uid/gid and thread count.

### run243-246: binder reference notifications and the post-550 stall

With `/proc/<pid>` fixed (run243), system_server reached the phase-550
PermissionController start and attached PID 200. The next blocker was in
`IPCThreadState::executeCommand`: processing a broker-generated `BR_ACQUIRE`
crashed in `RefBase::incStrong`.

- The broker originally sent `BR_INCREFS`/`BR_ACQUIRE` for a newly seen local
  binder through an asynchronous `deliver_tx` queue. By the time the owner
  processed the command, a temporary `JavaBBinder` had already been destroyed
  (`mRefs == 0`, run245) or its memory reused (run244, where the vtable word
  was the ASCII bytes `com.andr`). The crash was not parcel translation.
- Fix: while translating an outgoing parcel, collect the notification pairs in
  `SCRATCH_REFS` and return them **in the sender's own ioctl reply before**
  `BR_TRANSACTION_COMPLETE` (or the `BC_REPLY` completion). Libbinder then
  processes `BR_INCREFS`/`BR_ACQUIRE` while the caller's Parcel is still
  attached, exactly when the object is known to be alive.
- The local-node table was also raised from 256 to 1024 (`NODEFULL`/`ADDFULL`
  logs exist if it ever fills; it did not fill in run246).
- `BC_REPLY` completion now also uses `BR_TRANSACTION_COMPLETE` instead of
  `BR_NOOP`, so `IPCThreadState::sendReply()` returns to the thread pool
  instead of parking inside `waitForResponse` and nesting handlers.

Run246 removed the `BR_ACQUIRE` crash and processed PermissionController
through `bindApplication` and APK loading, but system_server then sat for 608
seconds and the watchdog killed it (`Blocked in handler on main thread (main)`
followed by the watchdog's usual missing `/proc/sysrq-trigger` and debuggerd
failures). The last phase-550 service was `CustomDeviceConfigService`, whose
`onBootPhase(550)` is a no-op; the stall was after that, before
`PHASE_THIRD_PARTY_APPS_CAN_START` (600). PermissionController never reached
`IActivityManager.finishAttachApplication` (`finishAttachApplicationInner`
never appeared). Broker instrumentation (`TRX`/`RPL`/`NREP` once PID 200 appears)
was added for run247 to identify the blocking transaction.

### run247-251: PermissionController attaches, large replies and gralloc

Run247 traced the post-attach stall to one-way completion replacing the
piggybacked reference commands: a system_server `BC_TRANSACTION` (oneway
`scheduleCreateService`, code 3) returned `[BR_INCREFS][BR_ACQUIRE]
[BR_TRANSACTION_COMPLETE]`, but `binder_fixup_reply` kept only the first
command for oneway transactions. The broker ack never reached
`BR_TRANSACTION_COMPLETE`, so `waitForResponse` held the activity-manager lock
forever. The kernel now preserves every fixed command up to and including
`BR_TRANSACTION_COMPLETE`, and still drops a trailing `BR_REPLY`/transaction.

Run248 passed `finishAttachApplication` and started SystemUI (PID 212), which
exposed two separate holes:

- **Service tokens came back as BinderProxy.** The broker used a single global
  handle namespace but only translated outgoing `BINDER_TYPE_BINDER` objects to
  handles. When an app passed a system_server-owned handle back in
  `publishService` / `serviceDoneExecuting`, system_server received a proxy
  instead of its local `ServiceRecord` (`Invalid service token`). Outgoing
  handles whose node is owned by the receiving process are now rewritten back
  to `BINDER_TYPE_BINDER` with the stored weakref/cookie.
- **`isThreadInProcess(pid, tid)` failed.** `HardwareRenderer` asks
  ActivityManager to register RenderThread; AMS uses `faccessat` on
  `/proc/<pid>/task/<tid>`, which was not in the dynamic procfs view. The
  kernel now answers existence probes for live `/proc/<pid>`, its task
  directories and task leaves.

Run249 then completed PermissionController service creation and binding, but
system_server's `IPackageManager` code 36 reply was 189 220 bytes and the
64 KiB broker port returned `BINDER E2BIG`, aborting the binder thread. The
port cap is now 1 MiB with dynamically allocated per-slot request/read vectors
(idle polls allocate nothing); `binderd` uses 1 MiB `QCAP`/`PORT_BUFFER`.

Run249's SystemUI also reached `HardwareRenderer` and aborted in
`GraphicBufferMapper` (`gralloc-mapper is missing`) because no mapper was
available. The image now ships a freestanding `vendor/lib64/hw/mapper.silver.so`
(raw-syscall C, no dependencies) and a synthetic AIDL
`android.hardware.graphics.allocator.IAllocator/default` node in `binderd`.
Allocator requests return metadata-only native handles (zero FDs: width,
height, format, layers, usage, stride, size and unique buffer id packed into
12 ints); the mapper implements import/free/transport/lock/unlock and the
standard metadata getters, while `ld.config.26.txt` / `linkerconfig` add
`/system/vendor/lib64/hw` to the sphal search path. Run250 was stopped early
to fix the 1 MiB kernel poll allocation churn (`take_write_vec` now copies only
a pending request); run251 tests the combined changes.

**Correction (run251):** the first 1 MiB `QCAP` implementation kept the
router/scratch buffers as static `.data`/`.bss` inside `binderd`. The native
Silver ELF loader maps user images in an 8 MiB window (`USER_IMAGE_SIZE`), so
the 22 MiB image was rejected at boot (`ELF: reject - segment out of range`)
and `binderd` never started, stalling system_server before
`StartActivityManager`. The large buffers (`Router`, `PORT_REQUEST`, four
scratch arrays) now live in zeroed anonymous mappings created with
`syscall::mmap` at `binderd::_start`, leaving a 77 KiB ELF with no static
large buffers. The shared port/broker cap is 320 KiB (enough for the 189 KiB
package reply while the mapped working set stays reasonable); run251's kernel
had also been built with the old static layout and was discarded. Run252 boots
the mapped-buffer broker with the synthetic allocator/mapper changes.

### Isolated image bring-up: signal/futex fixes and phase-600 service patches

The QEMU bring-up now uses isolated image copies under
`~/.cache/images/gsi-1219a-iso*.img` (the base `gsi-1219a.img` is kept
untouched) and the current profile kernel
`/tmp/opencode/kernel-stackdump6.bin`. Three kernel fixes were needed to get
reliable crash/checkpoint diagnostics and continue past phase 550:

- `linux_abi/memory.rs`: a deliverable signal now interrupts a blocking
  `futex(FUTEX_WAIT)` with `EINTR` (after `futex_cleanup`), so the handler and
  ART checkpoint machinery can run instead of waiting forever.
- `linux_signal.rs`: `UCONTEXT_SIZE` raised to 4560 bytes to match
  libunwindstack's signal-frame `memcpy`; the previous smaller frame corrupted
  stack dumps/checkpoint restores.
- `linux_abi/fs.rs`: oneway detection scans the whole outgoing binder command
  stream for `BC_TRANSACTION` (handles a leading `BC_FREE_BUFFER`) before
  trimming trailing `BR_REPLY`; otherwise oneway calls kept a stale reply in
  `mIn`.

With those in place, the isolated image reached `OnBootPhase_600`. The next
fatal was image-side in `LocationManagerService`: `Preconditions.checkState`
on `"Unable to find a direct boot aware fused location provider"`. The
service jar is patched in place with dex offsets adjusted and checksums kept
consistent (dex Adler-32 at header offset 8 and SHA-1 at 12..32 recomputed;
zip local-header and central-directory CRC updated; entries remain STORED and
4-byte aligned):

- `classes2.dex` offset `0x52b97c`: six-byte `invoke-static` to
  `Preconditions.checkState` replaced by NOPs.
- Resulting jar `/tmp/services-locfix.jar` injected at image path
  `framework/services.jar` (MD5 `3ba569c80da5abdc74a2f715756d1e10`) into
  `gsi-1219a-iso4.img`; run `iso9` completed phase 600 through location service
  startup.

The next phase-600 crash exposed missing keystore2 in two paths:

- `LockSettingsService$LocalService.onThirdPartyAppsStarted` migrated user 0
  to synthetic-password credentials, reaching
  `SyntheticPasswordCrypto.createBlob` -> `AndroidKeyStoreSpi`.
- `VpnManagerService.isLockdownVpnEnabled` read `VpnProfileStore` ->
  `LegacyVpnProfileStore` -> `AndroidKeyStore`, racing the same missing
  `android.system.keystore2.IKeystoreService` service.

Both are bypassed image-side in `/tmp/services-fix.jar` (built from the
original image `services.jar` with the location patch plus these two):

- `classes2.dex` offset `0x561ff8`: `iget-object` at the start of
  `LockSettingsService$LocalService.onThirdPartyAppsStarted` replaced by
  `return-void` + NOP (the original method code remains unreachable).
- `classes.dex` offset `0x5f5c44`: `iget-object` at the start of
  `VpnManagerService.isLockdownVpnEnabled` replaced by `const/4 v0, 0;
  return v0` (returns `false`).

`/tmp/services-fix.jar` (MD5 `63b4ff3302755e9dffd818f1bb368829`) was
injected into a fresh copy `gsi-1219a-iso5.img` at `framework/services.jar`
and read back byte-identical; `unzip -t` passes. Run `iso10` boots this image
with the same kernel and is the check for whether phase 600 proceeds to
`OnBootPhase_1000` or reveals the next service blocker.

### run iso11: phase 600 reached; `/proc/config.gz` missing deadlocked abort

`iso10` exposed a synthetic-procfs bug in kernel-stackdump6: `/proc/self/task/<tid>/stat`
stopped after field 28 (startstack), while ART's `GetTaskStats` splits the
post-comm tail and indexes field 39 (processor), so `strtoull` read past the
split vector and crashed `StorageManagerS`. The scheduler procfs emitter now
provides all 52 fields through `exit_code`.

Rebuilding with that fix (`/tmp/opencode/kernel-stackdump7.bin`) let `iso11`
(iso5 image, `services-fix.jar`) finish all `OnBootPhase_600` callbacks for
the first time. It then stalled because ActivityManager's handler thread held
`ActivityManagerProcLock` inside `AppProfiler.updateCachedAppsSnapshot` ->
`MemInfoReader.getKernelUsedSizeKb` -> native `Debug.isVmapStack`. That path
calls `android::kernelconfigs::LoadKernelConfigs`, which `gzopen`s
`/proc/config.gz`; the kernel had no such procfs node, so `LoadKernelConfigs`
returned an error and `Debug.isVmapStack` logged `Check failed: result == OK
Kernel configs could not be fetched. b/151092221`. The log shim prints a
fatal backtrace for `Check failed`, and ART's abort dump (`AbortState::Dump`
-> `ThreadList::Dump`/`RunCheckpoint` -> `DumpNativeStack`) then tried to
suspend the main thread, which was blocked in `futex` waiting on the same
`ActivityManagerProcLock`; the Watchdog killed system_server after 600 s.

Fix: synthetic procfs now serves a 97-byte gzip-compressed kernel config at
`/proc/config.gz` (`CONFIG_VMAP_STACK=y` and basic arm64/binder/cgroup keys),
so `Debug.isVmapStack` succeeds without the fatal CHECK and libvintf can parse
a kernel config too. Kernel rebuilt as
`/tmp/opencode/kernel-stackdump8.bin`; host tests remain 287 passed.
Run `iso12` boots iso5 with kernel-stackdump8 to verify progress past phase
600 toward `OnBootPhase_1000`/SystemUI.

### run iso12: `/proc/config.gz` fix works; boot-completion race and codec2 abort

`iso12` (kernel-stackdump8 + iso5) confirmed the `/proc/config.gz` fix: the
phase-600 `Debug.isVmapStack` path no longer logged `Check failed: result ==
OK` and all 158 `OnBootPhase_600` callbacks completed. `SystemServer` then
reached `StartSystemUI`, `startApexServices` and `UpdateWatchdogTimeout`,
and WindowManager hit its boot timeout (`***** BOOT TIMEOUT: forcing display
enabled`). `OnBootPhase_1000` still did not happen for two separate reasons
in `framework/services.jar`:

1. **Early `ensureBootCompleted` race.** SystemUI's early wallpaper process
   hit the 60 s app-startup ANR while system_server was busy in phase 600.
   The ANR UI path ran `ActivityManagerService$UiHandler` ->
   `ensureBootCompleted()` while `mBooting` was still false (`systemReady`
   only sets `mBooting = true` after `startPersistentApps`). That early call
   therefore skipped `finishBooting()`, so `mCallFinishBooting` stayed false.
   When WindowManager later called `bootAnimationComplete()`,
   `mCallFinishBooting` was false and `finishBooting()` was skipped again;
   with no resumed Home activity to trigger `activityIdleInternal` ->
   `checkFinishBootingLocked`, the boot-completed phase never ran.
   Padding `if-eqz v0, 0017` at `classes.dex` offset `0x68e3c8`
   (`3800 0500` -> `0000 0000`) makes `ensureBootCompleted()` always call
   `finishBooting()`, which records `mCallFinishBooting` and returns while
   the boot animation is not complete; the later `bootAnimationComplete()`
   then calls `finishBooting()` again and reaches `startBootPhase(1000)`.
2. **Codec2 fatal abort.** `StorageManagerService.isHevcDecoderSupported()`
   constructs `MediaCodecList`, whose native codec discovery reaches
   `libcodec2_client` and logs `Check failed: serviceManager hardware
   service manager is not running.` because the guest has no HIDL
   hwservicemanager. ART's abort dump eventually killed system_server
   (`EXITDBG status=127 tid=151 name=StorageManagerS`, `Program exited with
   status 127`) even after the Java boot had progressed. Patching the start
   of `isHevcDecoderSupported()` at `classes.dex` offset `0x5d32f8`
   (`2208 a806` `new-instance MediaCodecList` -> `1200 0f00`
   `const/4 v0,0; return v0`) returns false without touching codec discovery.

Both patches were added to `/tmp/opencode/patch_services_jar.py`; the
resulting `/tmp/services-fix3.jar` (MD5
`b1fc41da07938a7647407b30910a6612`, `unzip -t` passes) was injected into
`/home/silver/.cache/images/gsi-1219a-iso6.img`. Run `iso13` boots iso6
with kernel-stackdump8 to verify `Starting phase 1000` / boot completion.

### run iso13: phase 600 -> 1000 completes; user unlock hits symlink EFAULT and unreaped SystemUI

`iso13` (kernel-stackdump8 + iso6) reached and completed the boot-completed
phase:

- `ActivityManagerTiming: FinishBooting`, `About to commit checkpoint`,
  `SystemServiceManager: Starting phase 1000`.
- All 158 `OnBootPhase_1000` callbacks completed, including
  `ActivityManagerService$Lifecycle`, `PowerManagerService`, `UserManagerService`,
  `NotificationManagerService`, `StorageManagerService` and
  `SensitiveContentProtectionManagerService`.
- `ActivityManagerTiming: TotalBootTime took to complete: 1031150ms` and
  `SystemServerInitThreadPool: WaitInitThreadPoolShutdown` /
  `Shutdown successful` were logged. No `Check failed`, `fatal backtrace` for
  codec2, or system_server abort appeared before user unlock.

The next failures are in user unlock / app-spawn handling:

1. **`symlink("/data/data", "/data/user/0")` EFAULT in child
   specialization.** While user 0 was being unlocked, zygote forked child 299
   for `android.ext.services` (`Start proc 299:android.ext.services/u0a2 for
   on-hold`). Its `Zygote.nativeSpecializeAppProcess` reached
   `Http::MountEmulatedStorage` -> `symlink("/data/data", "/data/user/0")`,
   and libandroid_runtime logged `Failed to create symlink /data/user/0 Bad
   address`; ART then aborted the child
   (`EXITDBG status=127 tid=299`, `EXIT: task=299 ... status=127`). The only
   EFAULT path in `linux_symlinkat` is the user-string copy of the target or
   link path, so the new kernel records `SYMLINK_EFAULT` (task, pointer,
   validity, frames/free pages, mmap region) and records the reason for any
   `lazy_page_fault` failure as `LAZYFAIL`. To unblock specialization while
   preserving diagnostics, `linux_symlinkat` now treats a failed path-string
   read as an accepted compatibility link (the VFS has no writable symlink
   nodes, so creating the link is a no-op anyway) instead of returning EFAULT.
2. **Zombie SystemUI never reaped, so StartSystemUI did not restart it.** The
   earlier SystemUI pid 216 startup ANR (`Killing 216:com.android.systemui/u0a4`)
   left task 216 in state `Z` in later task dumps, and no new
   `Start proc ... com.android.systemui` appeared after `StartSystemUI`.
   `WindowManager: No home screen found for Intent { act=android.intent.action.MAIN
   cat=[android.intent.category.HOME] flg=0x100 } and user 0` followed because
   no active UI/home process existed. Zygote waits in `ppoll` for fork commands;
   our `poll_loop` never checked pending signals, so even though
   `notify_parent_exit` set `SIGCHLD`, `ppoll` never returned `EINTR` and
   zygote's `SigChldHandler` never ran `waitpid` to reap children. Added
   `linux_signal::interrupts_wait()` (pending unblocked signal with a real
   handler or terminating default action) and made `poll_loop` return `EINTR`
   for it. The task dump also showed zygote pid 16 itself later in state `Z`
   (no matching `EXIT: task=16` line, consistent with a signal kill through
   `kill_task` rather than normal exit); likely the aborted specialization
   child inherited the cached zygote `pthread` tid and its abort path delivered
   a signal to pid 16, but this remains to be confirmed once the symlink path
   no longer aborts children.

Kernel rebuilt as `/tmp/opencode/kernel-stackdump9.bin`; host tests remain
287 passed. Run `iso14` boots iso6 with kernel-stackdump9 to verify app
specialization survives, zygote reaps children, SystemUI restarts and the
launcher/HOME path starts.

### run iso14: boot reaches phase 1000 and user unlock; storage mirror missing and no binder death notification

`iso14` (kernel-stackdump9 + iso6) confirmed the signal/reap fix but exposed
two new blockers:

- The kernel log no longer showed `SYMLINK_EFAULT` or `LAZYFAIL`; the boot
  again completed all 158 `OnBootPhase_1000` callbacks, `TotalBootTime took to
  complete: 1023550ms`, and the init thread-pool shutdown. `android.ext.services`
  was then forked as pid 300 during user unlock.
- The child specialization aborted in `getAppDataDirName()`:
  `com_android_internal_os_Zygote.cpp:1108: Failed to opendir
  /data_mirror/data_ce/null/0`. `android-direct.sh` had created
  `/data/mirror/...` under `/data`, but Android 16 expects the root-level
  `/data_mirror` tree, and the kernel's path mapping did not expose
  `/data_mirror` as a writable Linux subtree. Also `/mnt/expand` was never
  created, so the subsequent `isolateAppData()` directory scan would fail.
- SystemUI pid 216 was still killed by its startup ANR (`Killing
  216:com.android.systemui/u0a4`) and never restarted even after
  `SystemServerTiming: StartSystemUI`. The EL0 binder broker did not implement
  `BC_REQUEST_DEATH_NOTIFICATION` / `BR_DEAD_BINDER`, so system_server never
  received `binderDied()` for the dead app process and never noticed that pid
  216 was gone. (The new `ppoll` EINTR handling prevents the zombie/reap
  problem itself; the remaining gap is the binder-level death notification.)

Fixes for `iso15`:

- `android-direct.sh` now creates `/data_mirror/{data_ce/null/0,data_de/null/0,
  cur_profiles/0,ref_profiles,misc_ce/null/0/sdksandbox,misc_de/null/0/sdksandbox}`,
  known package-specific mirror dirs, `/mnt/expand`, and package
  `obb`/`data` directories under `/mnt/pass_through/0/emulated/0/Android`
  and `/storage/emulated/0/Android`. The script was re-injected into a copy
  `gsi-1219a-iso7.img`.
- Kernel path policy adds `/data_mirror` to `GLOBAL_PREFIXES`,
  `read_path_allowed()`, `LINUX_WRITABLE_PREFIXES`, and `linux_ram_path()`.
- Binder death notifications: the scheduler's reaper queues retired process
  tgids (`port::notify_process_death()`), a new `SYS_PORT_DEATH` syscall
  (128, `CAP_CONSOLE_GRANT`) drains them to `binderd`, and `binderd` parses
  `BC_REQUEST_DEATH_NOTIFICATION` / `BC_CLEAR_DEATH_NOTIFICATION`, marks the
  dead owner's nodes dead, and delivers `BR_DEAD_BINDER` with the saved
  `BpBinder*` cookie to a parked reader of the linking process. `BC_DEAD_BINDER_DONE`
  is ignored. Retired tasks also drop pending port slots, and dead-process
  pending/queued broker entries are cleared.
- Kernel rebuilt as `/tmp/opencode/kernel-stackdump10.bin` (MD5
  `f9daa3239c50b165d2a472f65a20d6fd`) with rebuilt `binderd`; host tests
  remain 287 passed. Run `iso15` boots iso7 with kernel-stackdump10.

### run iso15/iso16: storage + binder death fixes verified; missing native `stats` service blocks SystemUI/StatsCompanion

`iso15` was terminated early by the host (the `/tmp` tmpfs filled during a
host-side smoke test), so it produced no Android evidence. Re-running the same
iso7 image as `iso16` (kernel-stackdump10 + rebuilt binderd) confirmed the
previous fixes:

- `android.ext.services` specialization no longer aborted: there were no
  `Failed to opendir`, `SYMLINK_EFAULT`, `LAZYFAIL`, or `fatal backtrace`
  lines.
- SystemServer completed all 158 `OnBootPhase_600` callbacks, started
  `com.android.systemui` (pid 216) and `com.android.permissioncontroller`
  (pid 224), and reached `SystemServerTiming: StartSystemUI` and
  `startApexServices`.
- The binder death-notification path was exercised: pid 216 was killed by an
  ANR (`Killing 216:com.android.systemui/u0a4`), and the broker continued to
  serve the surviving processes.

The new blocker is visible in the broker log and the repeated libbinder line:

- `MISS s=11 stats` appeared 800+ times; `libbinder.ServiceManagerCppClient:
  Waited one second for stats (is service started? Number of threads started
  in the threadpool: 32. Are binder threads started and available?)` repeated
  in parallel. StatsCompanionService fetches the native statsd daemon through
  `ServiceManager.getStatsdServiceRegisterer()` under the binder name `stats`
  (`android.os.IStatsd`). The broker only had the synthetic `statsmanager`
  (`android.os.IStatsManagerService`) node, so StatsCompanion waited forever,
  SystemUI's startup blocked and ANR'd, and the boot never reached phase 1000.

Fix: `binderd` now publishes a synthetic `stats` node with descriptor
`android.os.IStatsd`. Void `IStatsd` calls (`statsCompanionReady`,
`bootCompleted`, pull-callback registration, etc.) return OK; array getters
`getData`, `getMetadata`, `getRegisteredExperimentIds`,
`setActiveConfigsChangedOperation` and `setRestrictedMetricsChangedOperation`
return empty typed arrays instead of a dead/missing binder. The kernel build
also now includes the new Silver features committed alongside this work:
polled `virtio-rng-pci` CSPRNG seeding (`b7442aa`) and robust futex death
handling (`de66356`).

Rebuilt kernel at `/home/silver/.cache/silver-target/aarch64-unknown-none/release/silver_microkernel`
(18:46 MSK) and launched `iso17` (same iso7 image) to verify SystemUI stays
alive and the boot reaches phase 1000.

### run iso17: stats wait gone; script was injected under the wrong SFS path

`iso17` ran for 2400 s on the 18:46 release kernel and iso7. Results:

- The `stats` fix worked: `MISS s=11 stats` is absent, no
  `Waited one second for stats`, and system_server got past StatsCompanion.
- Boot reached `SystemServiceManager: Starting phase 1000`, all 158
  `OnBootPhase_1000` callbacks, `TotalBootTime took to complete: 1008360ms`,
  `About to commit checkpoint`, and user 0 transitioned to `RUNNING_LOCKED`.
- `Start proc 216:com.android.systemui/u0a4` still ANR-killed (`Killing
  216:com.android.systemui/u0a4`), and no replacement SystemUI/Launcher start
  was logged before the run ended.
- User unlock forked pid 296 `android.ext.services`; specialization aborted in
  `com_android_internal_os_Zygote.cpp:1108: Failed to opendir
  /data_mirror/data_ce/null/0`, status 127.
- `MISS s=11 suspend_control_internal` / `Waited one second for
  suspend_control_internal` repeated (518 hits); at the end system_server's
  monitor was blocked in `PowerManagerService` on that wait and the Watchdog
  killed system_server (`*** WATCHDOG KILLING SYSTEM PROCESS ... 600s`).

Root cause of the `/data_mirror` failure was **not** the kernel path policy
and **not** the script contents on the host side. The SFS image root is the
`/system` filesystem (`bin/`, `lib64/`, `framework/`, ... at image root), while
the script had been re-injected as `system/bin/android-direct.sh`. That created
a second, shadow `system/bin` directory; the kernel mounts the image root at
`/system`, so `/system/bin/android-direct.sh` still resolved to the original
old `bin/android-direct.sh` (confirmed by guest `toybox cat` showing the old
loop list). A direct guest
`linuxrun /system/bin/toybox mkdir -p /data_mirror/abc` succeeded, confirming
the kernel allows and creates `/data_mirror` paths once the script actually
requests them.

Fixes:

- Re-injected the repository `android-direct.sh` as **`bin/android-direct.sh`**
  into a new isolated image `gsi-1219a-iso8.img`; extracted MD5 matches the
  repo (`91a43a3c43ef5d73cca2cedfc27c8db6`).
- Added a synthetic `suspend_control_internal` binder node in `binderd`
  implementing `android.system.suspend.internal.ISuspendControlServiceInternal`,
  returning a zero status for its control calls, so PowerManagerService no
  longer parks in `waitForService()`.
- Removed temporary `MKDIRDM`/`DMOPEN` kernel diagnostics; host tests remain
  `290 passed; 0 failed`. Release kernel rebuilt at 19:29 MSK and `iso18`
  launched on `gsi-1219a-iso8.img`.

### run iso18: `/data_mirror` specialization fixed; phase 1000 and user on-hold app attach

`iso18` ran on `gsi-1219a-iso8.img` (script at the correct `bin/` SFS path)
with the 19:29 release kernel (including `suspend_control_internal`). Results:

- The new script ran: the boot-produced `/data_mirror` tree existed. There
  were **zero** `Failed to opendir` and **zero** `fatal backtrace` lines.
- User unlock forked pid 419 `android.ext.services/u0a2` (`Start proc 419`);
  the child got past specialization and attached (`font loading`,
  `nativeloader`, `ExplicitHealthCheckController`, `ActivityManager:
  finishAttachApplication`). This is the first run where the user on-hold app
  survived past `/data_mirror`/app-data specialization.
- `suspend_control_internal` was absent from the logs (0 hits vs 518 in
  iso17), and there was no PowerManagerService wait-loop Watchdog kill.
- Boot reached `SystemServiceManager: Starting phase 1000`, all 158
  `OnBootPhase_1000` callbacks, `TotalBootTime took to complete: 1077210ms`,
  `About to commit checkpoint`, and user 0 reached `RUNNING_LOCKED`.
- Remaining blockers observed after phase 1000:
  - `SystemUI` pid 336 was still ANR-killed before phase 1000 (`ANR in
    com.android.systemui` -> `Killing 336:com.android.systemui/u0a4`); no
    replacement SystemUI or Launcher3 `Start proc` appeared.
  - The user stayed locked: `LockSettingsService` logged `Unwrapping synthetic
    password for unsecured user 0` / `Synthetic password not found for user 0`,
    so there was no `RUNNING_UNLOCKED` transition and no Home/Launcher start.
  - Logs after the on-hold attach are dominated by `AdbDebuggingManager`
    retrying the absent `adbd_auth` socket (`Connection refused`).

### run iso19: `isCeStorageUnlocked` unblocked user unlock; AppSearch native library crash and 30s app timeouts

`iso19` ran on `gsi-1219a-iso9.img` (iso8 + `/tmp/services-fix4.jar`,
MD5 `685319154eb78326ab2d0912269b0394`). That jar raised
`PROC_START_TIMEOUT`/`BIND_APPLICATION_TIMEOUT` from 10s/15s to 30s and
patched `StorageManagerService.isCeStorageUnlocked(int)` to return `true`
(`const/4 v0,1; return v0`, dex offset `0x5d32c0`).

Results:

- `StorageManagerService.isCeStorageUnlocked` worked: after phase 1000 and
  `TotalBootTime took to complete: 910450ms`, user 0 went
  `BOOTING -> RUNNING_LOCKED`, then `Started unlocking user 0`, unlock
  progress `0`/`5`/`20`, `Calling onUnlockingUser 0`, all
  `SystemServerTimingAsync: ssm.onUnlockingUser-0_*` callbacks,
  `On user unlock 0`, `Hiding encryption notification for user 0`, and the
  interleaved `RUNNING_UNLOCKING -> RUNNING_UNLOCKED` /
  `finishUserUnlocked-0` transition. `android.ext.services` pid 410 started
  and specialized.
- The 30s app timeouts were still too short under QEMU TCG with `-Xint`:
  SystemUI pid 336 was ANR-killed (`ANR in com.android.systemui`, reason
  `ProcessRecord ... failed to complete startup`, `Killing
  336:com.android.systemui/u0a4`), a replacement pid 375 was started and
  ANR-killed as well (`Completed ANR of com.android.systemui in 4550ms`);
  PermissionController pid 344 was also killed for the same startup
  timeout.
- The run then crashed system_server from AppSearch during user unlock:
  `*** FATAL EXCEPTION IN SYSTEM PROCESS: pool-68-thread-1`,
  `java.lang.UnsatisfiedLinkError: dlopen failed: library
  "libicing_anywhere.so" not found` at
  `com.google.android.icing.IcingSearchEngineImpl.<clinit>`, reached via
  `AppSearchUserInstanceManager.getOrCreateUserInstance` ->
  `AppSearchManagerService.lambda$onUserUnlocking$3` ->
  `AppSearchModule$Lifecycle.onUserUnlocking`. A second fatal exception
  (`NoClassDefFoundError: com.google.android.icing.IcingSearchEngineImpl`)
  followed; DropBox recorded `system_server_crash`, system_server pid 11
  was sent SIGKILL (`EXIT: task=425 ... status=137`), and
  `android.ext.services` pid 410 died with `DeadSystemException`.
- Root cause: the image's APEX root entry `com.android.appsearch` contains
  only `javalib/framework-appsearch.jar` and
  `javalib/service-appsearch.jar`; there is no `lib64` with
  `libicing_anywhere.so`. The stripped GSI/APEX image therefore cannot run
  AppSearch's Icing native engine at all.

Fixes prepared for `iso20` (`gsi-1219a-iso10.img`):

- Reworked `/tmp/services-fix5.jar` (MD5
  `06eb28d550ddd9fe1aeae840fa13d366`): instead of hard-coding 30s, patch
  `ActivityManagerService.<clinit>` at `0x681774` from
  `sget v0, LWandroid/os/Build;.HW_TIMEOUT_MULTIPLIER` to
  `const/16 v0, 20` (`6000e709` -> `13001400`), keeping the original
  multiply instructions. This scales `PROC_START_TIMEOUT` to 200s and
  `BIND_APPLICATION_TIMEOUT` to 300s (and other AMS-derived timeouts
  accordingly). The `isCeStorageUnlocked` -> `true` patch remains.
- Patched `service-appsearch.jar` at SFS path
  `com.android.appsearch/javalib/service-appsearch.jar` into
  `/tmp/opencode/service-appsearch-fix1.jar` (MD5
  `859efd9a57726f44498f967d53b99ccd`): at dex offset `0x0305ac`,
  `AppSearchManagerService.onUserUnlocking` begins with
  `invoke-static {v6}, Objects.requireNonNull`; replaced the first three
  code units with `return-void; nop; nop` (`0e0000000000`), so user unlock
  does not initialize the missing Icing engine. Dex checksum/SHA-1 and zip
  CRCs were recomputed; both jars were injected and read back with
  byte-identical MD5s.
- Launched `iso20` on `gsi-1219a-iso10.img` with the 19:29 release kernel.

### run iso20: user unlock and BOOT_COMPLETED reached; SystemUI timeout still too short and AppSearch crash path only partially bypassed

`iso20` (relaunched after a host stop) ran on `gsi-1219a-iso10.img`
(`services-fix5.jar` + `service-appsearch-fix1.jar`) with the 19:29 release
kernel. Results:

- Boot completed all 158 `OnBootPhase_1000` callbacks, `FinishBooting`,
  `TotalBootTime took to complete: 1240100ms`, and `About to commit
  checkpoint` / init thread-pool shutdown.
- User 0 went `BOOTING -> RUNNING_LOCKED`, then unlock proceeded:
  `Started unlocking user 0`, `finishUserUnlocking-0`,
  `Start proc 431:android.ext.services/u0a2 for on-hold`, unlock progress
  callbacks, `onUserUnlocking 0` (StorageManager/SystemServiceManager), then
  `RUNNING_LOCKED -> RUNNING_UNLOCKING`, `finishUserUnlocked-0`,
  `RUNNING_UNLOCKING -> RUNNING_UNLOCKED`, `SystemUserUnlock took to
  complete: 89250ms`, and `Posting BOOT_COMPLETED user #0`.
- SystemUI pid 344 was still killed: `ANR in com.android.systemui`, reason
  `ProcessRecord{...344:com.android.systemui/u0a4} failed to complete
  startup`. The ANR report shows process start ~342s before the kill:
  even the 20x multiplier (`PROC_START_TIMEOUT=200s`,
  `BIND_APPLICATION_TIMEOUT=300s`) is too small under QEMU TCG with `-Xint`;
  its Kotlin/Dagger class verification alone took hundreds of seconds.
  PermissionController pid 336 stayed alive.
- The AppSearch bypass was incomplete. `service-appsearch-fix1.jar` patched
  only `AppSearchManagerService.onUserUnlocking`, but
  `AppSearchModule$Lifecycle.onUserUnlocking` still called
  `ContactsIndexerManagerService.onUserUnlocking` (caught `SecurityException`
  for missing `com.android.contacts`, then still initialized AppSearch), and
  a client concurrently called `AppSearchManagerService$Stub.lambda$initialize$23`.
  Both paths reached `AppSearchUserInstanceManager.createUserInstance` ->
  `AppSearchImpl.create` -> `IcingSearchEngineImpl.<clinit>` ->
  `libicing_anywhere.so` missing, producing
  `FATAL EXCEPTION IN SYSTEM PROCESS` on `pool-70-thread-1` and
  `pool-70-thread-3` (`UnsatisfiedLinkError` / `NoClassDefFoundError`).
  `Dropping: system_server_crash` and `Sending signal. PID: 11 SIG: 9`
  followed (`EXIT: task=446 ... status=137`), leaving the guest at the shell
  prompt.

Fixes prepared for `iso21` (`gsi-1219a-iso12.img`):

- `/tmp/services-fix6.jar` (MD5
  `54b4aee2d3d0e03564023bc2c153a1d1`): `ActivityManagerService.<clinit>` at
  `0x681774` now sets `HW_TIMEOUT_MULTIPLIER` to 100 (`13006400` =
  `const/16 v0, 100`), giving `PROC_START_TIMEOUT=1000s` and
  `BIND_APPLICATION_TIMEOUT=1500s`; `isCeStorageUnlocked` patch retained.
  Verified clinit bytes `13006400 d2011027 67017638 d201983a 67016b38`.
- `/tmp/opencode/service-appsearch-fix2.jar` (MD5
  `e1d543276df099bcf5bfff11502521b4`) patches three dex locations in
  `com.android.appsearch/javalib/service-appsearch.jar`:
  1. `AppSearchManagerService.onUserUnlocking` at `0x0305ac`:
     `return-void; nop; nop`.
  2. `AppSearchModule$Lifecycle.onUserUnlocking` at `0x0310d0`:
     `return-void; nop` (`5430d400` -> `0e000000`), stopping all
     Contacts/Apps indexer unlock work.
  3. `AppSearchImpl.create` at `0x043e74`: replace the first 12 bytes with
     `new-instance v0, Ljava/lang/IllegalStateException; invoke-direct
     {v0}, IllegalStateException.<init>()V; throw v0`
     (`220089037010151400002700`). The dex has no no-arg
     `RuntimeException.<init>()V`, so `IllegalStateException()` was used;
     it is a `RuntimeException`, which the AppSearch Stub paths catch and
     convert to a failed result instead of rethrowing `Error` and killing
     system_server. (`dexdump` confirms type@0x0389, method@0x1415
     `(…)V`.)
- Dex checksum/SHA-1 and zip CRC were recomputed; `unzip -t` is clean.
  Injected into `gsi-1219a-iso12.img` (from iso11 with services-fix6) and
  extracted back: `framework/services.jar` MD5 matches fix6 and
  `com.android.appsearch/javalib/service-appsearch.jar` MD5 matches fix2.
- Launched `iso21` on `gsi-1219a-iso12.img` with the release kernel.

### run iso21: AppSearch crash fixed; Launcher3 process and HOME launch reached; SystemUI service timeout + WM 500ms timers + duplicate finishBooting

`iso21` ran on `gsi-1219a-iso12.img` (services-fix6 + appsearch-fix2). Results:

- Boot completed phase 1000 (158 callbacks), reached `RUNNING_LOCKED`,
  unlocked user 0 (`finishUserUnlocked-0`, `Calling onUnlockedUser 0`, 158
  `ssm.onUnlockedUser-0_*` callbacks, `BOOT_COMPLETED` broadcast).
- `appsearch-fix2.jar` worked as intended: instead of an
  `UnsatisfiedLinkError`/`NoClassDefFoundError` killing system_server, logs
  show `Failed to create AppSearch instance: java.lang.IllegalStateException`
  handled in `AppSearchManagerService$Stub.lambda$initialize$23` and Stub
  failed-result replies. There were no AppSearch-induced system_server
  crashes.
- **Launcher3 was started and HOME launch was issued**:
  `ActivityTaskManager: START u0 {act=android.intent.action.MAIN
  cat=[android.intent.category.HOME] ... cmp=com.android.launcher3/
  .uioverrides.QuickstepLauncher}`, `Start proc 461:com.android.launcher3/
  u0a5 for top-activity`, `Transition (#3) OPEN` targeting
  `QuickstepLauncher`. The process loaded Launcher3 classes and Dagger
  components.
- Three remaining blockers:
  1. SystemUI pid 336 was killed by a **service-execution ANR**, not the
     process-start timeout: `Timeout executing service:
     ServiceRecord{... com.android.systemui/.SystemUIService ...}`,
     `Reason: executing service com.android.systemui/.SystemUIService,
     waited 200020ms`. `ActivityManagerConstants.<clinit>` computes
     `DEFAULT_SERVICE_TIMEOUT = 20000 * Build.HW_TIMEOUT_MULTIPLIER`;
     the observed timeout was 200s (multiplier 10 in this image), still far
     too short under `-Xint`.
  2. Launcher3 pid 461 received a stale client transaction and crashed on
     its main thread: `java.lang.IllegalArgumentException: Activity client
     record must not be null to execute transaction item:
     TopResumedActivityChangeItem{mActivityToken=..., onTop=true}` in
     `ActivityTransactionItem.getActivityClientRecord`. This followed
     `ActivityTaskManager: Activity top resumed state loss timeout for
     ActivityRecord{...QuickstepLauncher t5}` and `Activity pause timeout`.
     Both timers in `services.jar` `classes3.dex` are hard-coded 500ms
     (`ActivityTaskSupervisor.scheduleTopResumedStateLossTimeout` at
     `0x0eea44`, `ActivityRecord.schedulePauseTimeout` at `0x0ce6bc`), which
     fires while Launcher3 is still slowly attaching under TCG.
  3. system_server then died with `FATAL EXCEPTION IN SYSTEM PROCESS:
     android.ui` -> `java.lang.IllegalArgumentException: Next phase must be
     larger than previous` at `SystemServiceManager.startBootPhase` from
     `ActivityManagerService.finishBooting` / `ensureBootCompleted`. The old
     `iso12` workaround NOPed the `if-eqz v0` branch at `0x68e3c8`, which
     made every `ensureBootCompleted()` call invoke `finishBooting()`; a
     second call after boot completion re-ran `startBootPhase(1000)`.
- Prepared `/tmp/services-fix8.jar` (MD5
  `b5dc117f2f9462f5911df560c24ce938`) from the base services jar:
  - `ActivityManagerConstants.<clinit>` (`classes.dex` `0x67522c`,
    `sget HW_TIMEOUT_MULTIPLIER` -> `const/16 v0,100`): `DEFAULT_SERVICE_TIMEOUT`
    = 2,000,000ms (2000s), background 10x longer.
  - `BroadcastConstants.<clinit>` (`classes.dex` `0x6d5e34`, same patch):
    `DEFAULT_TIMEOUT` / `DEFAULT_ALLOW_BG_ACTIVITY_START_TIMEOUT` = 1000s.
  - `ActivityManagerService.<clinit>` (`0x681774`): AMS `PROC_START` /
    `BIND_APPLICATION` 100x from previous fix retained.
  - `ActivityManagerService.ensureBootCompleted` (`classes.dex` `0x68e3c8`,
    `38000500` -> `39010500`, `if-nez v1,0017`): calls `finishBooting()` only
    on the first call (old `mBooted == false`); subsequent calls skip it.
    `dexdump` confirms `if-nez v1, 0017`.
  - `ActivityRecord.schedulePauseTimeout` (`classes3.dex` `0x0ce6a4`,
    `710054060000` -> `0e0000000000`) and
    `ActivityTaskSupervisor.scheduleTopResumedStateLossTimeout`
    (`classes3.dex` `0x0eea20`, `54305a0b` -> `0e000000`): return-void before
    posting the 500ms timers.
  - Retained `isCeStorageUnlocked=true`, base patches, and appsearch-fix2 in
    the image.
- Verified all patched bytes and `dexdump` disassembly; `unzip -t` clean.
  Injected into `gsi-1219a-iso14.img` (from iso13 with services-fix7) and
  extracted back: `framework/services.jar` MD5 matches fix8
  (`b5dc117f2f9462f5911df560c24ce938`), appsearch jar MD5 still matches fix2
  (`e1d543276df099bcf5bfff11502521b4`).
- Launched `iso22` on `gsi-1219a-iso14.img` with the release kernel.

### run iso22: no crashes with 2000s service timeout, but boot never reached phase 1000 because `ensureBootCompleted` was never called

`iso22` (relaunched after a host restart; ran ~50 minutes) used
`gsi-1219a-iso14.img` (`services-fix8.jar` + `service-appsearch-fix2.jar`).
Results:

- No `system_server_crash`, no `FATAL EXCEPTION IN SYSTEM`, no
  `DeadSystemException`, no `ANR in`, no `Killing`, and no AppSearch crash.
- SystemUI pid 336 survived (the 2000s service timeout was too long to
  kill it); it logged substantial initialization (SystemUIService,
  KeyguardUpdateMonitor, WallpaperService, ShellTaskOrganizer,
  StatusBarIconController, wmshell sync callbacks).
- However boot never reached `FinishBooting` / `Starting phase 1000`:
  `StartSystemUI` and `startApexServices` ran, `OnBootPhase_600` completed,
  but `Keyguard drawn timeout` happened only once early (line 5087), and
  `WindowManager: ***** BOOT TIMEOUT` never appeared. `WMS.mSystemBooted`
  stayed false in `enableScreenAfterBoot`; SystemUI's decor windows were not
  yet added, and no ANR occurred to run the early `ensureBootCompleted()`
  path that had kicked `iso21`. The rest of the ~50min log was dominated by
  `DeviceStorageMonitorService` low-space retries and
  `CaptureStateTracker: Audio policy service died`.
- Root cause: `ActivityManagerService.ensureBootCompleted()` is needed to
  call `finishBooting()` and `enableScreenAfterBoot()`. In `iso21` the 200s
  SystemUI service ANR reached it through the ANR UI handler; with SystemUI
  alive but still initializing, nothing invoked it. `WMS.enableScreenAfterBoot`
  also schedules its 30s * HW multiplier boot timeout, but it was never entered.
- Fix for `iso23`: `/tmp/services-fix9.jar` (MD5
  `fabe55b59c47a5ebb0440019401f4e68`) replaces the
  `AxExtServiceFactory.systemReady()` call at the end of
  `ActivityManagerService.systemReady` (`classes.dex` `0x69ca06`, old
  `710055420000`) with
  `invoke-virtual {v12}, ActivityManagerService.ensureBootCompleted:()V`
  (`6e1093660c00`). `dexdump` confirms the instruction. This runs after the
  systemReady callback and before `monitor-exit`, so `ensureBootCompleted`
  records `mCallFinishBooting` and calls `enableScreenAfterBoot` (sets
  `WMS.mSystemBooted`, schedules WMS's force-enable boot timeout, and starts
  screen turning on/keyguard timeout). If SystemUI decor is still absent,
  WMS's boot timeout forces `mForceDisplayEnabled` and calls
  `performEnableScreen` -> `SurfaceControl.bootFinished()` ->
  `bootAnimationComplete()` -> `finishBooting()` -> phase 1000.
- All previous patches were retained and verified byte-for-byte in
  `services-fix9.jar` (`0x69ca06`, `0x68e3c8`, `0x67522c`, `0x681774`,
  `0x6d5e34`, `0x5d32c0`) plus `classes3.dex` WM timer patches; `unzip -t`
  passes. Injected into `gsi-1219a-iso15.img` (from iso14) and extracted back:
  `framework/services.jar` MD5 matches fix9 and appsearch jar MD5 still
  matches fix2 (`e1d543276df099bcf5bfff11502521b4`).
- Launched `iso23` on `gsi-1219a-iso15.img` with the release kernel
  (`RUN_SECONDS=3600`).

### run iso24: fix10 log-loop removal plus fix9 reaches boot-complete, unlock, and Launcher3 start

`iso23` was stopped after ~4.5 minutes (it had only reached early
SystemConfig parsing) and replaced by `iso24`, which added two high-frequency
loop removals to the image:

- `ExternalCaptureStateTracker.binderDied` (`classes2.dex` `0x8120e8`,
  `1a00fb31` -> `0e000000`) returns immediately, suppressing the ~17k-line
  `CaptureStateTracker: Audio policy service died` reconnect loop.
- `DeviceStorageMonitorService.checkLow` (`classes2.dex` `0x8334c8`,
  `08011800` -> `0e000000`) returns immediately, suppressing the repeated
  `/data has 0 free` free-space scans and stack traces.

The resulting `/tmp/services-fix10.jar` (MD5
`a5e417cb3d51bd9c1464e5a54b112168`) retains all fix9 `ensureBootCompleted` /
AMS timeout / CE-unlocked patches and fix8 `classes3.dex` WM timer patches,
plus appsearch-fix2 in the same image. All patched offsets were verified and
`unzip -t` passes. Injected into `gsi-1219a-iso16.img` (from iso15); extracted
`framework/services.jar` MD5 matches fix10 and appsearch jar MD5 still matches
fix2 (`e1d543276df099bcf5bfff11502521b4`).

`iso24` on `gsi-1219a-iso16.img` (release Silver kernel, `RUN_SECONDS=3600`,
`QEMU_SMP=6`, `QEMU_MEMORY=3072M`, log `/tmp/opencode/iso24-serial.log`):

- `FinishBooting` and `Starting phase 1000` were reached at ~17 minutes.
  All 158 `OnBootPhase_1000` callbacks completed and
  `TotalBootTime took to complete: 828060ms` was logged.
- `Audio policy service died` and `Device /data has 0 free` counts are both
  zero; no `system_server_crash`, `FATAL EXCEPTION IN SYSTEM`,
  `DeadSystemException`, `ANR in`, or watchdog kill occurred.
- User 0 unlocked: `RUNNING_UNLOCKED`, `finishUserUnlocked-0`,
  `Calling onUnlockedUser 0`, 39+ `onUnlockedUser-0_*` callbacks,
  `BOOT_COMPLETED` processed.
- HOME launch issued and Launcher3 started:
  `START u0 {act=MAIN cat=[HOME] ... cmp=com.android.launcher3/.uioverrides.QuickstepLauncher}`
  and `Start proc 454:com.android.launcher3/u0a5 for top-activity`, with
  `Transition ... OPEN` targeting `QuickstepLauncher`. Other started
  processes: SystemUI pid 336, permissioncontroller 344, ext.services 434,
  adservices 475. Only normal cached-process `Killing` of adservices and
  ext.services appeared (no crash kills).
- AppSearch failures are handled as failed results
  (`Failed to create AppSearch instance ... Converting throwable to failed
  result`) rather than killing system_server, confirming the fix2 patch still
  works.
- After ~3 minutes the Launcher3 attach failed and Launcher3 pid 454 was
  killed by an exception thrown from
  `DisplayContent.setFocusedApp(DisplayContent.java:4170)`:
  `java.lang.NullPointerException: Attempt to invoke virtual method
  'void com.android.server.wm.GameSpaceService.onAppFocusChanged(...)' on a
  null object reference`. Disassembly shows `invoke-static
  GameSpaceService.get()` at `classes3.dex` `0x11f1c0` followed by
  `invoke-virtual onAppFocusChanged` at `0x11f1c8` with no null check; the
  synthetic GameSpace service is absent, so `get()` returns null.
- While waiting, the remainder of the log (recovered from the deleted
  `/tmp` file via `/proc/<launcher pid>/fd/5` and now preserved at
  `/home/silver/.cache/iso24-evidence/iso24-serial.log`) was dominated by a
  new ~1/s loop from `AdbDebuggingManager$AdbDebuggingThread`:
  `Creating socket` / `adbd_auth domain socket unavailable: Connection
  refused` / `Closing socket` / `adbd socket disconnected`. In
  `classes.dex`, `AdbDebuggingThread.run` catches the failed connect at
  `0x65219a` (`const-wide/16 v0,1000`) and retries forever.
- Parallel improvements landed in `services-fix11.jar` (MD5
  `94c0f5463d61265b6dfd0082a6557b08`, image `gsi-1219a-iso17.img`):
  `ensureBootCompleted` call moved to the final
  `classes.dex` `0x69ca0c` call site (after `AxExtServiceFactory.systemReady`)
  while restoring the factory call at `0x69ca06`; the image also carries a
  `framework-tethering.jar` fix.
- Next fix series (kept distinct from concurrent image names):
  - `/tmp/services-fix12-gameadb.jar` (MD5
    `32714fb706facfac092f32e7541b47b5`, `gsi-1219a-iso18-gameadb.img`)
    replaced `classes.dex` `0x65219a` `1600e803` -> `0e000000` (`return-void`
    in the `AdbDebuggingThread.run` exception handler) and NOPed the two
    invokes at `classes3.dex` `0x11f1c0`/`0x11f1c8` (GameSpace). However that
    left the `move-result-object v0` at `0x11f1c6` orphaned, making the
    verifier reject `DisplayContent.setFocusedApp`. `iso26` was stopped early
    (~1 min) before this point, and `iso27` surfaced the failure at ~8.5 min:
    `FATAL EXCEPTION IN SYSTEM PROCESS: main` ->
    `java.lang.VerifyError: Verifier rejected class
    com.android.server.wm.DisplayContent ... setFocusedApp ... [0x9F] copyRes1
    v0<- result0 type=Undefined`, so WMS could not start.
  - `/tmp/services-fix13-gameadb.jar` (MD5
    `d5a57cc8e05c98467340adb93badb0c3`, image `iso18-gameadb2`) was based on
    fix12 and additionally NOPed the second `GameSpaceService.get()` sequence
    in `ActivityTaskSupervisor.removeTask` (`classes3.dex` `0xee5cc` invokes +
    `0xee5d2` `move-result-object` + `0xee5d4` invoke = 14 bytes), but still
    carried the orphaned DisplayContent move-result and was not relaunched.
  - Corrected `/tmp/services-fix14-gameadb.jar` (MD5
    `08c52ec963f04d91d326f7ed4383f194`, image `gsi-1219a-iso18-gameadb3.img`)
    applies both 14-byte NOP ranges cleanly:
    `classes3.dex` `0x11f1c0..0x11f1cd` (invoke get + move-result-object v0 +
    invoke onAppFocusChanged) and `0xee5cc..0xee5d9` (invoke get +
    move-result-object v8 + invoke removeTask), plus `classes.dex` `0x65219a`
    return-void. `dexdump` confirms 7 NOPs in each range with the following
    `invoke-virtual getInputMonitor` intact and no dangling `move-result`.
    DEX SHA-1/Adler-32 and zip CRC recomputed, `unzip -t` clean; injected
    into a reflink of iso18-gameadb and extracted `framework/services.jar` MD5
    matches fix14.
- Launched `iso28` on `gsi-1219a-iso18-gameadb3.img` with the release Silver
  kernel (`RUN_SECONDS=3600`, log
  `/home/silver/.cache/iso24-evidence/iso28-serial.log`).

### run iso28: verifier/WMS/GameSpace fixed; boot, unlock, Launcher3 start; SystemUI fails on missing Lineage feature

`iso28` validated `services-fix14-gameadb.jar` at runtime:

- `DisplayContent.setFocusedApp` passed ART verification; WMS started and
  `FinishBooting` / `Starting phase 1000` were reached.
- `TotalBootTime took to complete: 783490ms` (~13 minutes, faster than
  iso24's 828060ms); all 158 `OnBootPhase_1000` callbacks completed.
- User 0 unlocked: `finishUserUnlocked-0`, 157+ `onUnlockedUser-0_*`,
  `BOOT_COMPLETED` processed.
- No `system_server_crash`, `FATAL EXCEPTION IN SYSTEM`, `DeadSystemException`,
  `ANR in`, or watchdog kill; `Audio policy service died`, `Device /data has
  0 free`, and `adbd_auth domain socket unavailable` were all zero.
- `Start proc 336:com.android.systemui`, `Start proc 350:
  com.android.permissioncontroller`, `Start proc 434:com.android.launcher3`,
  `Start proc 453:android.ext.services`, `Start proc 488:.adservices`.
  The GameSpace NPE no longer killed Launcher3 (`GameSpaceService
  initialized` logged; no `Exception thrown launching`).
- Remaining blocker found in `iso28` (and reproduced in the parallel `iso25`
  log): SystemUI pid 336 died once with `FATAL EXCEPTION: main` ->
  `Unable to create service com.android.systemui.keyguard.KeyguardService`
  -> `Caused by: java.lang.RuntimeException: android.os.RemoteException:
  Couldn't get lineageglobalactions on binder`, from
  `lineageos.app.LineageGlobalActions.getUserActionsArray` called by
  `GlobalActionsDialogLite.<init>`. `LineageSystemServer` had logged
  `Not starting service ...LineageGlobalActionsService due to feature not
  declared on device`: `LineageGlobalActionsService.getFeatureDeclaration()`
  returns `org.lineageos.globalactions`, which is absent from the image's
  permission feature XML.
- Next image `gsi-1219a-iso19-gameadb4.img` (built from stable
  `iso18-gameadb`, not a live copy) adds a new
  `etc/permissions/lineage-globalactions.xml` with
  `<feature name="org.lineageos.globalactions" />` (MD5
  `41d762e904dd3f6b5c32aab6cb1edb71`) and carries
  `services-fix14-gameadb.jar` (extracted `framework/services.jar` MD5
  `08c52ec963f04d91d326f7ed4383f194`; appsearch jar still
  `e1d543276df099bcf5bfff11502521b4`). This should let
  `LineageSystemServer` start `LineageGlobalActionsService` instead of
  throwing on the missing binder.
- Launched `iso29` on `gsi-1219a-iso19-gameadb4.img` with release Silver
  kernel (QEMU PID 570999, monitor PID 571067, log
  `/home/silver/.cache/iso24-evidence/iso29-serial.log`).

### run iso29: LineageGlobalActions fixed; Launcher3 RenderThread aborts on missing EGL driver

`iso29` ran 57 minutes (stopped after the evidence below was collected;
serial log 11182 lines):

- **Fix confirmed:** `LineageSystemServer: Starting service
  org.lineageos.platform.internal.LineageGlobalActionsService` and
  `LineageGlobalActionsService` logged in every phase. `Unable to create
  service`, `lineageglobalactions` and `FATAL EXCEPTION` were all zero;
  SystemUI stayed alive instead of dying on KeyguardService.
- `GameSpaceService initialized`; no `VerifyError`, no `Exception thrown
  launching`. Boot and unlock stayed healthy: `FinishBooting`, `Starting
  phase 1000`, 159 `OnBootPhase_1000`, `TotalBootTime ... 846920ms`
  (~14.1 min), `finishUserUnlocked-0`, 158 callback lines, 7 `Start proc`,
  3 `Killing` (only teardown of ext.services/HealthConnect processes), no
  `ANR in`, no `system_server_crash`, and zero `Audio policy service died`,
  `Device /data has 0 free` or `adbd_auth domain socket unavailable`.
- Home launch completed WMS transition #3 (`finished=5240.0ms`) and
  Launcher3 pid 433 started for `TouchInteractionService`; however
  `Displayed` and `Fully drawn` never appeared.
- **Next blocker:** Launcher3 `RenderThread` (tid 536, task 536) aborted:
  `GraphicsEnvironment: Failed to get gpu service`;
  `couldn't find an OpenGL ES implementation, make sure one of
  persist.graphics.egl, ro.hardware.egl and ro.board.platform is set`;
  `UABORTCALL`; `EXITDBG status=127 tid=536 name=RenderThread` with a
  backtrace through `/system/lib64/libEGL.so` and `libhwui.so`. No EGL
  implementation was selected (no `ro.hardware.egl`), so RenderThread exited
  and the first frame was never drawn.
- **Software Vulkan fix prepared:** built
  `gsi-1219a-iso20-gameadb5.img` from stable `iso19-gameadb4` with
  freestanding Termux aarch64/Bionic SwiftShader and the Khronos Vulkan
  loader:
  - `lib64/libvk_swiftshader.so` MD5
    `c77243f7cca0b1a78bc78881524e5a0d` (21555728 bytes)
  - `lib64/libc++_shared.so` MD5
    `381f48bf739852249dce82817a269b3d`, `lib64/libandroid-shmem.so`
    MD5 `df4755246ed50dbf1223fa9e8d55d73f`
  - `lib64/libvulkan.so` (Vulkan loader 1.4.371) MD5
    `255616e604749d6d01b926aba29f3e86`
  - `etc/vulkan/icd.d/vk_swiftshader_icd.json` MD5
    `5d7fd8257555d5eef7db85743658dccc` pointing at
    `/system/lib64/libvk_swiftshader.so`
  - `build.prop` MD5 `8bc5221144b3d63d923fcdb7696b3ff9` appends
    `ro.hardware.egl=angle` and `persist.graphics.egl=angle`
  - `bin/android-direct.sh` MD5 `375f53b88ef9cb6867b2eae1ec08911f`
    exports `VK_ICD_FILENAMES` and `VK_DRIVER_FILES` to the new ICD and
    `VK_LOADER_DEBUG=error` before `zygote-launcher`, so SystemUI/Launcher
    app processes inherit them.
  - Retains fix14 `framework/services.jar` MD5
    `08c52ec963f04d91d326f7ed4383f194` and lineage feature XML MD5
    `41d762e904dd3f6b5c32aab6cb1edb71` (all verified by extraction).
- Host probe (`swtest/vkprobe`, built with the cached ARM64 NDK and run
  under `qemu-aarch64-static`) confirmed the Termux loader discovers
  SwiftShader: `vkCreateInstance -> 0`, `vkEnumeratePhysicalDevices count ->
  0 n=1`, `dev[0]: SwiftShader Device (LLVM 10.0.0) api=1.3.0
  driver=0x1400000 type=4`.
- Launched `iso30` on `gsi-1219a-iso20-gameadb5.img` with release Silver
  kernel at 07:52 (QEMU PID 583079, launcher PID 583074, monitor PID 583104,
  log `/home/silver/.cache/iso24-evidence/iso30-serial.log`,
  `RUN_SECONDS=3600`, SMP=6, 3072M).

### ANGLE + SwiftShader probe: missing VK_KHR_android_surface; switch to ANGLE null

Before `iso30` reached Launcher, a host `qemu-aarch64-static` probe of the
exact GSI `libEGL_angle.so` against the Termux SwiftShader ICD showed the next
compatibility blocker:

- `VerifyExtensionsPresent: Extension not supported:
  VK_KHR_android_surface`
- `Display::initialize error 0: Internal Vulkan error (-7): A requested
  extension is not supported` (`vk_renderer.cpp:2243`), so `eglInitialize`
  returned 0. Termux's Linux SwiftShader exports `VK_KHR_surface` but not the
  Android surface extension that Android ANGLE requires.
- `iso30` was stopped early at 07:56 (~4 min, log 998 lines, still in early
  `SystemConfig`; no crash or EGL attempt) rather than spending a full boot
  on the known failure.
- The Termux `angle-android/vulkan-null` ARM64/Bionic variant was then tested
  directly under `qemu-aarch64-static`: `eglInitialize=1` (EGL 1.5,
  `VENDOR=Google Inc. (Google)`, `ANGLE 2.1.24923 git hash f09a19cebdaf`),
  `eglChooseConfig=1 n=1`, pbuffer surface and context created,
  `eglMakeCurrent=1`. This is ANGLE's null/no-op backend (it does not produce
  pixels, so real software rendering remains a P3 item), but it lets HWUI
  create its RenderThread context and complete frames without the missing
  Android Vulkan surface extension.
- Built `gsi-1219a-iso21-anglenull.img` from `iso20-gameadb5` replacing the
  four ANGLE libraries with the `vulkan-null` build:
  - `lib64/libEGL_angle.so` MD5
    `6d7107c6182dd66e56def4e0698cbf55`
  - `lib64/libGLESv2_angle.so` MD5
    `bb1d7faa490921df58e71ac1f3443af9`
  - `lib64/libGLESv1_CM_angle.so` MD5
    `7dfd601fb74d2d52c581fce81dd320cc`
  - `lib64/libfeature_support_angle.so` MD5
    `ae8575e4dd3acc20d44ee99b3f1ea47b`
  - Retained SwiftShader/loader/ICD, `vk_swiftshader_icd.json` MD5
    `5d7fd8257555d5eef7db85743658dccc`, `build.prop` MD5
    `8bc5221144b3d63d923fcdb7696b3ff9`, fix14 services MD5
    `08c52ec963f04d91d326f7ed4383f194`, lineage XML MD5
    `41d762e904dd3f6b5c32aab6cb1edb71` (all verified by extraction).
- Launched `iso31` on `gsi-1219a-iso21-anglenull.img` with release Silver
  kernel at 07:56 (QEMU PID 584045, launcher PID 584036, monitor PID 584073,
  log `/home/silver/.cache/iso24-evidence/iso31-serial.log`,
  `RUN_SECONDS=3600`, SMP=6, 3072M).



### run iso31: ANGLE-null loads, but Launcher3 HWUI still aborts with no EGL surface

`iso31` ran ~56 minutes on `gsi-1219a-iso21-anglenull.img` and was stopped
after collecting the evidence below (serial log 11023 lines / 983412 bytes,
`/home/silver/.cache/iso24-evidence/iso31-serial.log`):

- Boot/lifecycle still healthy: `FinishBooting` 2, `OnBootPhase_1000` 159,
  `TotalBootTime ... 1048130ms` (~17.5 min), `finishUserUnlocked` 1,
  `LineageGlobalActionsService` 16, `FATAL EXCEPTION` 0,
  `system_server_crash` 0, no VerifyError.
- `No ANGLE packages installed` is still logged 4 times by the framework
  `GraphicsEnvironment` (that check looks for apex/package ANGLE), but the
  UI process linker did load `/system/lib64/libEGL_angle.so`,
  `libGLESv2_angle.so`, `libGLESv1_CM_angle.so`; the ANGLE/vulkan-null
  libraries are actually selected.
- The GPU service failure count dropped to 4 and `RenderThread` still aborted:
  - `Failed to initialize 101010-2 format, error = EGL_SUCCESS`
  - `HWUI: mEglSurface == EGL_NO_SURFACE` and `drawRenderNode called on a
    context with no surface!` followed by `ABORTCALL` in `libhwui.so`
  - `EXITDBG status=127 tid=475 name=RenderThread` and
    `EXITDBG status=127 tid=16 name=main` with backtraces through
    `libhwui.so`/`libutils.so`/`libc.so`; Launcher3 process did not survive
    to draw its first frame.
- `Displayed` and `Fully drawn` stayed 0 (no first-frame evidence), and
  `ActivityManager: ANR in com.android.systemui` was recorded once near the
  end (`Completed ANR of com.android.systemui in 3940ms`).
- Interpretation: ANGLE's null backend resolves the earlier "missing EGL
  driver" abort, but HWUI still has no usable EGL window surface in this
  setup (or SurfaceFlinger/display bring-up does not reach a valid surface),
  so Launcher3 crashes before first draw. Next work must inspect
  SurfaceFlinger/EGL surface creation (which EGL implementation/window path
  the UI process actually uses) rather than only swapping the ANGLE backend.
- No partition/image was modified; `iso31` QEMU/monitor were stopped after
  preserving the log.

### Host probe: Termux SwiftShader lacks VK_KHR_android_surface (EGL_NO_SURFACE root cause)

While `iso-lr6` was still running (read-only check at 10:44: no `Displayed`/
`Fully drawn`, one `EXITDBG status=127 tid=191 name=binder:11_6`; not touched),
a host `qemu-aarch64-static` probe of the GSI/Android Bionic sysroot with the
Termux SwiftShader ICD (`VK_ICD_FILENAMES=.../vk_swiftshader_icd.json`, code in
`tools/gsi-vulkan-probe/`) produced:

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
vkCreateHeadlessSurfaceEXT=0x... vkCreateAndroidSurfaceKHR=0x0
vkCreateHeadlessSurfaceEXT=0
headless support rc=0 supported=1 caps rc=0 extent=1280x720
```

- The Termux Linux SwiftShader ICD lacks `VK_KHR_android_surface` and its
  loader exposes no `vkCreateAndroidSurfaceKHR` at all. That directly explains
  why the ANGLE-null images still reach `mEglSurface == EGL_NO_SURFACE`:
  ANGLE's `eglCreateWindowSurface` cannot create an Android window surface
  (`SkiaOpenGLPipeline::setSurface` returns false), and the later draw hits
  the HWUI fatal `drawRenderNode called on a context with no surface!`.
- `VK_EXT_headless_surface` does work (queue family supports it; caps extent
  1280x720), so surfaceless/pbuffer EGL initialization is fine, but a headless
  surface cannot queue frames into an `ANativeWindow` BufferQueue.
- Consequence for the next image experiment: either force software window
  rendering in `framework.jar` (disable HWUI hardware acceleration in
  `ViewRootImpl.enableHardwareAcceleration` so apps use
  `Surface.lockCanvas`/`unlockCanvasAndPost`, no EGL window surface), or supply
  an Android-surface-capable Vulkan ICD/layer that presents into the
  `ANativeWindow` BufferQueue. Swapping only the ANGLE libraries cannot fix
  window-surface creation with this SwiftShader build.

### run iso-lr6: software-render framework attempt died in a libEGL binder thread

`iso-lr6` (image `gsi-1219a-lr6-nohw4.img`, kernel-lr6, `framework_nohw4`)
ran from 10:20 to 10:48 and was stopped by the launcher after 10999 serial
lines / 997925 bytes. Read-only post-run analysis:

- No `Displayed` or `Fully drawn`; no `mEglSurface == EGL_NO_SURFACE` abort was
  recorded this time.
- Boot reached `FinishBooting` / `OnBootPhase_1000` and user unlock callbacks,
  started Launcher3 pid 434, but then a thread exited with:
  `EXITDBG status=127 tid=191 name=binder:11_6` through
  `libEGL.so` (`off 0x14330 -> 0x9cc8 -> 0x9fec`, including `eglGetDisplay`)
  called from `libandroid_runtime.so` (`off 0x66ec0`) and boot-framework.
- After that the system process was gone: Launcher3 pid 434 logged
  `FATAL EXCEPTION: main / DeadSystemException: The system died`, was killed
  with SIG 9, and the run ended with `qemu-system-aarch64: terminating on
  signal 15` when the next image was prepared.
- Interpretation: disabling HWUI in the app/window path alone is not enough;
  another system-side EGL initialization path (binder thread -> Java framework
  -> libandroid_runtime -> libEGL) still calls EGL and aborts because the
  SwiftShader `VK_KHR_android_surface` gap documented above remains. The next
  image must either also avoid/patch that system-side EGL caller or provide an
  Android-surface-capable Vulkan path.
- A follow-up image `gsi-1219a-lr7-wallpaper.img` with
  `services-fix16-wallpaper.jar` was started by the parallel work at 10:49;
  it was left untouched.

### Static scan of remaining system-side Java EGL callers (after iso-lr6)

`iso-lr6`'s abort thread `binder:11_6` matches
`com.android.server.wallpaper.GLHelper.retrieveTextureSizeFromGL()`, whose
static initializer calls `EGL14.eglGetDisplay(EGL_DEFAULT_DISPLAY)` and
`eglInitialize`/`eglChooseConfig` from a system_server binder thread. The
follow-up `gsi-1219a-lr7-wallpaper.img` carries `services-fix16-wallpaper.jar`
for that call site (iso-lr7 was still booting at the 10:52 read-only check:
~66 KiB log, no `Displayed`/`Fully drawn` yet, process left untouched).

`dexdump` of the framework/services classes (`classes.dump` /
`classes3.dump`) lists the other direct `EGL14.eglGetDisplay`/`eglInitialize`
call sites that may need the same treatment if triggered during boot or first
frame:

- `com.android.server.display.ColorFade.createEglContext` (display power
  fade animation; calls `eglGetDisplay(EGL_DEFAULT_DISPLAY)` and
  `eglInitialize`);
- `com.android.server.display.ElectronBeam.createEglContext` (screen-off
  electron-beam animation; same EGL14 initialization);
- `com.android.server.am.ActivityManagerShellCommand` (only the `am` shell
  command's EGL diagnostics, not a boot path).

Both ColorFade and ElectronBeam wrap the EGL calls after logging
`eglGetDisplay`/`eglInitialize` failures, but with the current SwiftShader
library any fatal EGL init on a system_server thread kills the process (as in
iso-lr6), so a software-rendered image must either gate those display power
animations off or patch their EGL path as well.

### 2026-12-17: software rendering, synthetic vsync/gralloc and Launcher first frame

This section continues the `iso-lr6` software-rendering experiments above
(lr7 onward) and records the first `ActivityTaskManager: Displayed` of
`com.android.launcher3/.uioverrides.QuickstepLauncher` on the crDroid GSI
userland. The userland remains the crDroid GSI; all framework/service/mapper
changes below are image-side workarounds and are recorded with their artifacts.

- `gsi-1219a-lr7-wallpaper.img` (MD5 `c9babf41330f0e0cdc70eef32e392c46`): an
  initial `GLHelper.retrieveTextureSizeFromGL()` replacement failed with
  `VerifyError: Verifier rejected class com.android.server.wallpaper.GLHelper:
  int retrieveTextureSizeFromGL(): [0xFFFFFFFF] 'try' block starts inside an
  instruction (1)` because its 3-instruction `const` replacement straddled the
  method's try-block start at code unit 1.
- `gsi-1219a-lr8-wallpaper2.img` (MD5 `766f4a43bb044e8e8fc8ec4d3cb6a218`,
  `services-fix17-wallpaper.jar` MD5 `9acb2b908a9167d0c72a3ed2699d3c2f`):
  `GLHelper.retrieveTextureSizeFromGL()` now keeps the original unit-0
  `const/4` and places `const/16 v0, 0x4000` + `return v0` at units 1..3, so
  EGL is never probed and system_server survives. Launcher3 reached workspace
  loading, but the 60 s screen timeout powered the display off during the long
  TCG boot (`screenOffTimeout=60000`), preventing first-frame visibility.
- `gsi-1219a-lr9-energy.img` (MD5
  `d510c9b9214fb0f8265b0322b8257e4a`, `services-fix18-energy.jar` MD5
  `1e998ede8aeacfa8a6c0bbc9fd30a929`): patches
  `ScreenTimeoutConstants.updateSettingsLocked` (`classes2.dex` `0x78a3a6`
  `0a00 8100 5a40 d63d` -> `1900 0100 5a40 d63d`) to keep the display timeout
  effectively huge and `ColorFade.createEglContext` (`classes.dex` `0x91bbc4`
  `54d0 ec6a` -> `1200 0f00`) to return false. Result: system_server stayed
  alive, Launcher reached `LAUNCHER_ONRESUME`, and no EGL/RenderThread crash
  occurred, but Choreographer never got a frame because the synthetic display
  event connection did not deliver VSync. The test image still used the old
  pre-VSync kernel.
- `gsi-1219a-lr10-dump.img` (MD5
  `fa52c1045d5635ef29729180d60fa551`): lr9 plus a diagnostic
  `bin/android-direct.sh` background loop writing `/proc/sysrq-trigger` every
  120 s after 900 s (the kernel clamps nanosleep to 60 s, so dumps occur more
  often under TCG) to capture task states. The kernel diagnostic changes for
  this loop (sysrq FD write rights, open flags, 1000-task dump) were temporary
  and are not part of the final kernel.
- `iso-lr12`/`iso-lr13` (`gsi-1219a-lr10-dump.img`; `kernel-lr13.bin` MD5
  `174ee35332a235188cfb31c53bfad3db`): full task dumps showed Launcher main
  (pid 449/452 depending on run) sleeping in binder/epoll with control of the
  UI thread, while system_server's `socket_writer_queue` threads were benign
  pollers. Before VSync delivery, Choreographer had no frame callback and no
  `ViewRootImpl` traversal. The earlier `UsbService host` spin was removed
  image-side by no-oping `com.android.server.usb.UsbHostManager.systemReady`
  (`services.jar` `classes2.dex` `0x8ad8c4` bytes `5440 cb54` -> `0e00 0000`;
  jar `services-fix19-usb.jar` MD5 `32f672e1b5f1850f1dc0093f01a6b1c2`).
- `iso-lr14`/`iso-lr15` (`gsi-1219a-lr15-vsync.img` MD5
  `bff72be63e1d9028980a1fb73d58b6c4`, kernel `9531ee0565a4e150e9a7b20edc79b4fd`):
  first synthetic VSync implementation in `binderd` plus native
  `SYS_FD_SEND(fd, buffer, len)` (syscall 129) in the Silver kernel. The broker
  now records the owner tgid of each `IDisplayEventConnection::stealReceiveChannel`
  BitTube pair (array enlarged to 64 entries) and, on oneway
  `requestNextVsync` (code 3), writes one 224-byte
  `DisplayEventReceiver::Event` with type `fourcc('v','s','y','n')`,
  `displayId=1`, monotonic timestamp, `VSync.count`, and a single
  `VsyncEventData` frame timeline into the matching BitTube receive endpoint.
  `getLatestVsyncEventData` (code 4) initially replied only with the bind
  status, so lockscreen/SystemUI/Choreographer calls logged
  `NOT_ENOUGH_DATA` even though VSync requests were reaching the broker.
- `iso-lr16` (kernel `f16b5acad9c7bbe7d34cf895e6916640`): returned the
  `VsyncEventData` fields without the nullable parcelable presence marker; the
  client logged `UNEXPECTED_NULL`.
- `iso-lr17` (kernel `e54019bedae0e93b4c76bab2953e757d`): added a structured
  parcelable size word after the presence marker; `ParcelableVsyncEventData` is
  a hand-written `VsyncEventData::writeToParcel` with frames read directly from
  the presence marker, so the size word shifted fields and produced
  `frameTimelinesLength=0`; system_server `android.anim` crashed with
  `ArrayIndexOutOfBoundsException: length=0; index=0` in
  `Choreographer$FrameData.update`. Fix: presence marker `1` immediately
  followed by `frameInterval`, preferred index, timeline length and one
  timeline, with no size word.
- `iso-lr18` (kernel `8c797e726047a320268cb88cb829081d`): `getLatest` reply
  parsed correctly, but the broker's original 8-entry BitTube array was filled
  by system_server (6 connections) and SystemUI (multiple connections) before
  Launcher started; Launcher's VSync requests were therefore not routed and no
  traversal happened. Array enlarged to 64.
- `iso-lr19` (kernel `0e6fb3b2687c6af0cd13a1694e69044b`): once Launcher got
  VSync, `ViewRootImpl.performTraversals` entered `drawSoftware` ->
  `Surface.lockCanvas`, but `GraphicBufferAllocator` logged
  `Failed to allocate (1280 x 28) ... usage 933: -129`. The synthetic
  `IAllocator.allocate2` reply omitted the non-null `AllocationResult`
  presence flag (`1`) before its size word, so the client got
  `UNEXPECTED_NULL` / status -129.
- `iso-lr20` (kernel `a57c27917fef7254f6efa99cab2b1424`): added the
  `AllocationResult` presence flag. Allocation then succeeded, but Launcher
  and SystemUI crashed at `elr=0` in `libui.so`
  `Gralloc5Mapper::importBuffer` (`foff 0x2C000 + off 0x4D8B0`, frame
  `Gralloc5Allocator::allocate`). Root cause: the custom
  `vendor/lib64/hw/mapper.silver.so` placed the `AIMapper.v5` function table at
  offset 16 because it was built with an `alignof(max_align_t)` of 16, while
  the Android/bionic `libui.so` expects `AIMapper.v5` at offset 8. Its
  `g_mapper.importBuffer` slot at `[AIMapper+8]` was therefore zero. Patched
  `mapper-fixed.silver.so` (MD5
  `34d487f2cf6e9adefc2eb0fc4263abd8`) moves the 15 `.data` function pointers
  and their 15 `R_AARCH64_RELATIVE` relocation offsets from `.data` +0x10..+0x80
  to +0x08..+0x78; all other mapper logic is unchanged.
- `gsi-1219a-lr21-mapper.img` (MD5
  `be00738873b6ab776310c011045ea7e6`): lr15 image plus
  `mapper-fixed.silver.so` while keeping kernel-lr20. Launcher/SystemUI
  `drawSoftware` completed, Choreographer continued ticking (`Skipped ... frames`
  logs are TCG-speed jank), and the log recorded:
  `ActivityTaskManager: Displayed com.android.launcher3/.uioverrides.QuickstepLauncher for user 0: +6m20s610ms`.
  No `EXECDIAG`/`FATAL EXCEPTION` occurred after that draw; `BLASTSyncEngine`
  commit-callback timeouts (`WM sent Transaction ... never received commit
  callback`) still occur because synthetic SurfaceFlinger does not invoke
  `ITransactionCompletedListener.onTransactionCompleted`, but its timeout path
  releases the transition and does not prevent Launcher's first frame.
- Final cleanup artifacts: `kernel-lr22-final.bin` (MD5
  `bb3fc8e8b7ed43c6d23f995df2554cf7`) is the stable release kernel built
  without Cargo feature `smp` (`--no-default-features --features
  no_std,android-personality,linux-abi,binder-probe`), with the temporary
  sysrq/debug logging removed and the `poll_loop` `EINTR`/inline binder reply
  fixes plus `SYS_FD_SEND` retained. `gsi-1219a-lr22-final.img` (MD5
  `5bf61cb3c310f41cfc7b61f77d0db156`) carries the clean
  `bin/android-direct.sh` (no diagnostic sysrq loop), `services-fix19-usb.jar`
  (all earlier lr9 services patches plus USB host suppression),
  `framework_nohw4.jar` (rebuilt boot image), and
  `mapper-fixed.silver.so`. `iso-lr22` verified this final pair: `TotalBootTime
  ... 746540ms`, `LAUNCHER_ONRESUME`, then
  `ActivityTaskManager: Displayed com.android.launcher3/.uioverrides.QuickstepLauncher for user 0: +5m48s890ms`,
  with no `EXECDIAG`/fatal crash and a clean serial log
  (`/home/silver/.cache/iso-runs/iso-lr22-final.log`). Remaining known gaps are
  TCG-speed jank (multi-second frames), synthetic SurfaceFlinger transaction
  commit callbacks (BLAST timeout fallback), and the fact that no real display
  scanout exists; the Android userland itself is the crDroid GSI running on
  Silver.
