# Android / SilverAPK native host platform

This platform profile describes running WerewolfOS/Silver **native userland**
directly inside an ordinary Android app sandbox, without a VM, hypervisor,
crosvm, Gunyah/KVM or root. It is the "own iDroid" host path developed alongside
the QEMU Android 16 GSI bring-up (`docs/ANDROID-GSI.md`).

## Layer contract

| WerewolfOS layer | Android host implementation |
|---|---|
| Silver native ELF (`silvershell`, future `silverd`/tools) | Unmodified static AArch64 `ET_EXEC` loaded at low VA `0x40000000…` by `skernel` |
| Silver syscall ABI (`os/userspace/src/syscall.rs`) | `svc #0` in low VA trapped with a seccomp-BPF `SECCOMP_RET_TRAP` filter and handled in a SIGSYS handler in high-VA runtime/Bionic code |
| Kernel services (console, time, memory info, health) | Host Bionic equivalents (`write`, `nanosleep`, `clock_gettime`, `sysconf`, `getpid`, `read`) |
| SFS / filesystem | Host-backed SFS rooted at `SKERNEL_ROOT` (app sandbox root); `/sfs` and `/tmp` created at start. open/read/write/create/mkdir/unlink/rmdir/rename/replace/chdir/getcwd/read_dir/usage implemented |
| Process spawning | `SYS_SPAWN`/`SYS_SPAWN_ARGS`/`SYS_SPAWN_ARGS_CONSOLE` fork ordinary child processes, replace the low-VA guest image with packaged utility ELFs (`ls`, `cat`, `echo`, `say`, `utils`, `sl`), and wait/reap through `SYS_WAIT`/`SYS_WAIT_EVENT`; `run <path>` loads any static Silver ELF from SFS via `SYS_SPAWN_PATH` |
| Nameservice / IPC | Single-process register/lookup/receive/task-list stubs remain; mailbox IPC and `silverd` supervision are next |
| Android host process | Ordinary app child process (`libskernel.so`) in the app sandbox, app UID, Android seccomp mode 2; no root required |
| Guest stack | Dedicated low-VA stack at `0x60000000` (2 MiB), leaving high VA for Bionic/runtime syscalls |

The trap filter only traps syscalls whose instruction pointer has high 32 bits
zero (guest low VA); all high-VA Bionic/runtime Linux syscalls pass through
unchanged. The SIGSYS `ucontext` PC already points after the 4-byte `SVC`, so
the bridge never increments PC.

## Verified host (2026-12-17)

- Device: Realme GT Neo 5 (`ossi`, SM8475, Adreno730v3), Android 16 GSI
  `tdgsi_arm64_ab-user` (vendor Android 12, security patch 2026-09-01),
  KernelSU manager installed but not needed by the native path.
- No `/dev/gunyah` and no `/dev/kvm` present on the device; the native path
  works anyway.
- APK `dev.silver.shell` debug build launched `libskernel.so` from
  `nativeLibraryDir` as child of app pid; app process ran as UID `u0_a367` with
  `Seccomp: 2`, `Seccomp_filters: 1`.
- `silvershell` printed fastfetch (`WerewolfOS 1.0.3`, `Silver Microkernel
  1.0.3`, `Platform: Android host / SilverAPK native`) and `howl ready`;
  forwarded `help` produced the complete Howl command list in logcat (Wolfser
  command removed).
- FS/spawn verified in the app sandbox: `echo app-hello > /sfs/app.txt`
  created the file in app-root `/sfs` (10 bytes), `ls /sfs` spawned the
  `ls` utility and listed `readme.txt`; direct device tests also passed
  `cat`, `echo`, `say`, `seq`, `head`, `tail`, `wc`, `grep`, `cp`, `find`,
  `sl`, and `run /sfs/hello` (`Hello from ELF!`).
- Logging: each run writes a timestamped session log; export verified into
  `Download/WerewolfOS/silver-*.log.txt` via MediaStore (visible in the system
  Files/Documents app).
- Source: `vvirei333/SilverAPK` (`runtime/skernel/skernel.c`,
  `NativeRuntime.kt`, asset `app/src/main/assets/silver/silvershell`).
- Host AOSP stack bridge (2026-12-17): the app passes real `Build` identity
  and display geometry through `SKERNEL_PLATFORM` -> `SYS_PLATFORM_INFO`
  (verified in `fastfetch`: `Platform: oplus ossi (ossi) / Android 16
  (BP4A.251205.006 release-keys) / 1240x2772 @ 480dpi / arm64-v8a`) and
  writes a live AOSP host snapshot to `/sfs/aosp-host.txt`
  (`cat /sfs/aosp-host.txt` on the phone shows build/display/CPU/memory/
  battery/wifi+vpn transports/`QuickstepLauncher` home activity).
- Host Surface + touch bridge verified on Realme (`SilverAPK 184f1a6`): the
  Compose SurfaceView reports `state=running size=1144x450 frame=320`;
  guest `echo 4 2 ff0000 00ff00 0000ff ffffff ff00ff 00ffff ffff00 808080 >
  /sfs/fb.txt` is rendered onto the Android Surface (screenshot pixel check:
  all 8 cells match, `GUEST_FB_RENDERED True`), and `input tap`/`swipe`
  events are appended to `/sfs/input-events.txt` and read by the guest
  (`down/move/up` with local coordinates and pressure).
- Shared-memory device upgrade (`SilverAPK 83d3085`): `dev/display` (1 MiB) is
  mapped by the app and by the guest at `0x70000000` via Silver syscall 130;
  the guest `fbprobe` ELF (source `os/userspace/src/bin/fbprobe.rs`) drew a
  16x9 palette into the mapped pixels and consumed 103 touch events from the
  mapped input ring: `done frames=50 inputEvents=103`; the host reported
  `state=running size=1144x450 frame=467 dev=mapped guest=16x9 seq=51`.
- Guest -> crDroid/AOSP host services (`SilverAPK 6f25224`): Silver ELF
  `aospcmd` (source `os/userspace/src/bin/aospcmd.rs`) queues ops on the
  shared device command ring; the APK executes Android `Toast`,
  `ClipboardManager` and `NotificationManager` on the app main thread and
  writes acks to `/sfs/host-ack.txt`. Verified on Realme: acks
  `toast-shown`, `clipboard-set`, `notification-posted`; `dumpsys
  notification` shows `pkg=dev.silver.shell id=4200` title `crDroid GSI host
  bridge` with the guest message.
- AOSP framework probes in APK guest: `app_process64` can run packaged dex
  probes with ART/`framework.jar`/`services.jar`; `FrameworkBoot` verified
  Looper/ServiceManager/system context/`SystemServiceManager`, and
  `LocalBootstrapProbe` (same guest path) started `SystemServerInitThreadPool`,
  published a fake AIDL `IHealth/default` with a `ServiceManager.waitForServiceNative`
  JNI hook, passed `BatteryService` and `UiModeManagerService`, and started all
  14 probed real crDroid `SystemService`s (local `lights`, `clipboard`,
  `system_config`, `feature_flags`, `uimode`, `dropbox`, `transparency`,
  `tradeinmode`, `thermalservice`, `battery`, `batteryproperties`, `notification`);
  A real `SystemServer.main` bootstrap probe loads `libandroid_servers.so`
  with preloaded APEX libs, hooks `PowerManagerService` and
  `BatteryStatsService.nativeWaitWakeup`, reaches `startBootstrapServices`
  boot phase 100 (publishing `activity_task`, `batterystats`, `appops`,
  `dataloader_manager`, `power`, `thermalservice`, `recovery`, `lights`,
  `display`) and stops at `DisplayManagerService`
  `Timeout waiting for default display to be initialized`; full
  `zygote64`/`system_server` boot, SystemUI/Launcher and first frame remain open
  (`CRDROID_GSI_IN_APK.md`).

## Open work

- Host mailbox IPC/nameservice and `silverd` supervision; current `register`/
  `lookup`/`receive`/`task-list` are single-process stubs.
- More Silver syscall coverage (`power`, `mmap`, `freeze`, capability handles)
  with device log/test evidence for each newly bridged call.
- Real GPU/display path remains separate from the Android GSI bring-up; the
  native app currently hosts the text shell and utilities.
