# crDroid GSI stack in WerewolfOS/SilverAPK — verifiable checklist

Target rootfs: `/run/media/silver/New Volume/gsi-root` unpacked from
`crDroid-12.12-GSI_treble_arm64-ab-VANILLA-20260922.img.xz`
(`ro.crdroid.device=tdgsi_arm64_ab`, Android 16, display id
`BP4A.251205.006 release-keys`).  Device: Realme GT Neo 5 `2c0f09d9`.
Constraint: no flashing, no RAM boot, no QEMU on PC — all work inside the
APK sandbox.

## Verified in the APK sandbox (host Android/crDroid + Silver guest)

| Component | Evidence on Realme `2c0f09d9` | Status |
|---|---|---|
| Silver terminal / silvershell + supervisor | `howl ready`, `svc`, `ls /sfs`, logs in `Documents/logs/` | DONE |
| Virtio-net + host socket bridge | `ping 10.0.2.2` -> `PING OK`; `dns example.com` -> IP; `wget http://example.com` -> `HTTP 200, 577 bytes` | DONE |
| Host platform identity -> guest | `fastfetch`: `Platform: oplus ossi (ossi) / Android 16 (BP4A.251205.006 release-keys) / 1240x2772 @ 480dpi / arm64-v8a` | DONE |
| Host AOSP snapshot file | `cat /sfs/aosp-host.txt`: device/build/display/8 cpus/memory/battery 75/wifi+vpn/QuickstepLauncher | DONE |
| Shared-memory Surface + touch device | syscall 130 maps `dev/display` at `0x70000000`; `run /sfs/fbprobe`: `mapped shared display device`, `drew 16x9 color bars`, `done frames=50 inputEvents=103`; host `guest=16x9 seq=51`; screenshot palette matched | DONE |
| Toast host service | `run /sfs/aospcmd` ack `op=1 result=toast-shown` | DONE |
| Clipboard host service | ack `op=2 result=clipboard-set` | DONE |
| Notification host service | ack `op=3 result=notification-posted`; `dumpsys notification`: `pkg=dev.silver.shell id=4200`, title `crDroid GSI host bridge` | DONE |
| Audio tone host service | ack `op=4 result=tone-started` (`ToneGenerator` via `AudioManager`) | DONE |
| Audio PCM stream device | shared ring `0xA0000`; `aospcmd: queued pcm bytes=22050`; acks `op=audio-pcm result=played ... total=22050`; `dumpsys audio`: `AudioPlaybackConfiguration ... type:android.media.AudioTrack ... package:dev.silver.shell` | DONE |
| Vibrator host service | ack `op=5 result=vibrated` (`VibratorManager` one-shot vibration) | DONE |
| Activity lifecycle / Intent | ack `op=6 result=intent-started:android.settings.SETTINGS`; `dumpsys window`: focus `com.android.settings/com.android.settings.SubSettings` | DONE |
| Key input device | shared ring `0xB0000`; `run /sfs/keyprobe`: `key code=20 action=1`, `code=23 action=0/1`, `code=24 action=0/1` (DPAD/VOLUME_UP via `MainActivity.dispatchKeyEvent`) | DONE |
| AOSP framework/ART in APK guest | `SYS_SPAWN_LINUX_ARGS` + guest `linuxrun /system/bin/app_process64 /system/bin HelloAosp` (art staged read-only, `ANDROID_DATA` app files); logs `ART 2.1.0`, core framework classes OK, `services.jar`: `SystemServer OK methods=46`, `WindowManagerService 471`, `ActivityManagerService 717`, `PowerManagerService 309`, `PhoneWindowManager 348`, `PackageManagerService 329` | PARTIAL (classes load, no SystemServer instance yet) |
| Looper/ServiceManager/SystemServiceManager in APK guest | guest `linuxrun /system/bin/app_process64 /system/bin FrameworkBoot` on Realme: `HandlerThread Looper OK`, `Looper post=true delivered=true`, `ServiceManager list count=314`, live binder descriptors `IActivityManager`, `IActivityTaskManager`, `IPackageManager`, `IDisplayManager`, `IAudioService`, `IVibratorManagerService`, `IInputManager`, `IPowerManager`, `IStorageManager`, `IBatteryStats`, `INotificationManager`, `IClipboard`; `main Looper prepared`, `ActivityThread.systemMain`, `systemContext = android.app.ContextImpl`, `SystemServiceManager OK` (`startBootPhase/2`, `startService/1`, `startServiceFromJar/2`) | PARTIAL (real Looper/ServiceManager/system context/SSM; no SystemServer bootstrap loop or published services) |
| System-service fixtures in APK guest (`ServiceProbe`, `PublishProbe`) | `libandroid_servers` load fails on missing `libadb_pairing_server.so` (APEX namespace); direct `ServiceManager.addService` fails `SecurityException: App UIDs cannot add services.`; `LightsService` onStart/`PowerManagerService` nonce/`BatteryService` IHealth/`ClipboardService` IUserManager cast/`NotificationManagerService` caller package blockers recorded | PARTIAL (class loading + per-service diagnostics only) |
| Local framework bootstrap (`LocalBootstrapProbe`) in APK guest | guest `linuxrun /system/bin/app_process64 /system/bin LocalBootstrapProbe` log `silver-20261217-162652.log` on Realme: local `IServiceManager` proxy, dual `IBinder+IUserManager`/`IBinder+IActivityManager`/`IBinder+IContentService` proxies, fake `ContentProviderHolder`, context package patch `dev.silver.shell`, interface `LocalServices` stubs, generated `silver.stub.ActivityTaskManagerInternalStub`, `SystemServerInitThreadPool.start`, JNI `libsilver_aosp_stubs.so` with `LightsService.setLight_native` and `ServiceManager.waitForServiceNative` hook for fake AIDL `android.hardware.health.IHealth/default`; all 14 probed `SystemService`s started (`LightsService`, `ClipboardService`, `TwilightService`, `CachedDeviceStateService`, `SystemConfigService`, `FeatureFlagsService`, `SensorNotificationService`, `UiModeManagerService`, `DropBoxManagerService`, `BinaryTransparencyService`, `TradeInModeService`, `ThermalManagerService`, `BatteryService`, `NotificationManagerService`) with zero `startService` failures; published local services include `lights`, `clipboard`, `system_config`, `feature_flags`, `uimode`, `dropbox`, `transparency`, `tradeinmode`, `thermalservice`, `battery`, `batteryproperties`, `notification` and fake AIDL health entry | PARTIAL (BatteryService and UiModeManagerService now pass; real `zygote64`/`system_server`/SystemUI/Launcher first frame still not running) |
| Real SystemServer bootstrap attempt in APK sandbox | `tools/aosp-eval/SystemServerProbe.java` via app UID `app_process64`: 11 preloaded APEX/Bionic libs from APK `nativeLibraryDir`; `libandroid_servers.so` loads OK; CLASSPATH with `services.jar` + staged classes2/3 + `service-art.jar` + `service-crashrecovery.jar`; JNI hooks for `SystemProperties.native_set`, `SystemServer.startMemtrackProxyService`/`startIncrementalService`/`setIncrementalServiceSystemReady`, 7 `PowerManagerService` natives and `BatteryStatsService.nativeWaitWakeup` (`-1`) / `getRailEnergyPowerStats`; local `IServiceManager` + fake `apexservice`; real `SystemServer.main` publishes `system_server_dumper`, `protolog_configuration`, `platform_compat`, `platform_compat_native`, `file_integrity`, `device_identifiers`, `feature_flags`, `uri_grants`, `powerstats`, `activity_task`, `batterystats`, `appops`, `dataloader_manager`, `power`, `thermalservice`, `recovery`, `lights`, `display`, reaches boot phase 100, then fails `DisplayManagerService.onBootPhase`: `Timeout waiting for default display to be initialized. DefaultDisplay=null` | PARTIAL (gSuspendControl assertion removed; no zygote64/SystemUI/Launcher/first frame; no display adapter/SurfaceFlinger integration) |

## Not yet running inside our Silver/WerewolfOS guest

The unpacked crDroid rootfs contains `system/bin/init`, `app_process64`,
`surfaceflinger`, `audioserver`, `installd`, `servicemanager`,
`framework/services.jar`, `framework/framework.jar`, etc., but they are not
executing as the guest OS under our Silver kernel/Linux ABI inside the APK.
No crDroid zygote/system_server/SystemUI/Launcher first frame has been
obtained under our stack on the phone.

- [ ] Silver kernel + Linux ABI boot path inside the app sandbox (no QEMU,
      no flash/RAM boot) — architecture blocker: `libskernel.so` is a
      Silver-syscall host shim for Silver userland, not the EL0 kernel.
- [ ] crDroid `init`/`servicemanager`/`installd`/`surfaceflinger` guest boot
- [x] AOSP `app_process64`/ART + `framework.jar`/`services.jar` class loading
      inside the APK guest sandbox (see row above; `linuxrun` path)
- [x] `libandroid_servers.so` load + real `SystemServer.main` enters
      `startBootstrapServices` and reaches boot phase 100 in `app_process64`
      sandbox (partial progress via `SystemServerProbe.java`; stops at
      `DisplayManagerService` default-display timeout)
- [ ] `zygote64` + actual full `system_server` startup/Looper/ServiceManager
      boot on Silver Linux ABI inside APK
- [ ] SystemUI + Launcher3 first frame (guest-bridged to APK Surface)
- [ ] Full HAL set: display/composer, gralloc, audio HAL, vibrator HAL,
      input HAL, camera/sensors/telephony beyond host command passthrough
- [ ] crDroid settings/apps data and boot completion (`sys.boot_completed=1`)
      observed from the guest, not the host Android stack

## Next integration order

1. Audio/vibration/Intent host bridges (done above).
2. Expand host device contract: audio stream PCM (AudioTrack) and input
   keyevents into guest shared device.
3. AOSP framework layer: evaluate running crDroid framework jars under a
   Silver Linux ABI shim in the APK sandbox; record boot logs per component.

## Latest verified status — 2026-12-19

- The selected GSI identifies as Android 16, fingerprint
  `google/crdroid_gsi/tdgsi_arm64_ab:16/BP4A.251205.006/eng.androi:user/release-keys`.
- The latest `SystemServerProbe` session entered framework boot but still
  logged `BOOT FAILURE making Display Manager Service ready` and a WebView
  provider-signature preparation failure. No successful WebView page render
  was verified in this run.
- The probe process exited with status `137` after about 102 seconds. Treat the
  run as failed/unstable; do not describe the guest as a complete or stable
  Android OS. Settings/services and launcher experiments recorded earlier are
  partial guest-host integration, not a standalone GSI boot.
- SilverAPK now commits the exact GSI `NOTICE.xml.gz`, embeds it in the APK,
  and documents that the root MIT license does not apply to the GSI payload.
  See its [third-party notice inventory](https://github.com/vvirei333/SilverAPK/blob/main/THIRD_PARTY_NOTICES.md).

### Follow-up — 2026-12-19 16:50

- Waydroid 1.6.3 / Android 13 was brought online on the development host and
  used as a live behavior reference. Its Settings and Jelly Browser run as
  ordinary Android tasks/processes; HTTPS loaded in Jelly. This verifies the
  reference environment, not the Silver guest. Adaptive Settings Back on this
  wide display did not consistently return to the expected pane, so avoid
  treating one Waydroid navigation trace as a universal UI oracle.
- SilverAPK probe now reads the GSI WebView APK's actual signatures when
  indexing guest packages. The prior `WebViewUpdateServiceImpl2` null-signature
  failure is absent from Realme run `silver-20261219-164559.log`.
- Clearing `DisplayManagerGlobal.sInstance` when the guest-local `display`
  binder is published removes the later `CONTROL_DISPLAY_BRIGHTNESS` denial
  from `DisplayManagerService.systemReady()` in run
  `silver-20261219-164953.log`.
- The guest still does not complete boot: `NetworkManagementService` hits an
  unimplemented `INetd.firewallSetFirewallType`, then
  `ActivityManagerService.finishBooting()` fails in crDroid
  `LiveDisplayService.onBootPhase(1000)`. This run did not reach SystemUI, so
  the earlier PowerUI failure remains unverified. WebView provider discovery
  is fixed in the log; actual page rendering is still unverified.
