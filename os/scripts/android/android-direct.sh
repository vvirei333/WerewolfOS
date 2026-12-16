#!/system/bin/sh
# Direct (non-zygote) launch. ZygoteInit is what normally reads
# SYSTEMSERVERCLASSPATH; RuntimeInit only gets the ART `-classpath` option,
# so the whole system-server path must be spelled out here. service-art.jar
# holds com.android.server.art.ArtModuleServiceInitializer.
#
# ART derives odex paths for jars loaded from an APEX via GetSystemExtRoot(),
# which requires /system_ext to exist. Create an empty one; pointing
# SYSTEM_EXT_ROOT at /system instead makes SystemConfig read
# /system/etc/permissions twice and abort with "Duplicate permission
# definition".
# The AOSP init.environ.rc exports these; without ANDROID_DATA installd
# dereferences a null path while validating its storage roots.
export ANDROID_ROOT=/system
export ANDROID_DATA=/data
export ANDROID_ART_ROOT=/apex/com.android.art
export ANDROID_I18N_ROOT=/apex/com.android.i18n
export ANDROID_TZDATA_ROOT=/apex/com.android.tzdata
export ANDROID_STORAGE=/storage
export ASEC_MOUNTPOINT=/mnt/asec
if ! /system/bin/toybox mkdir -p /system_ext 2>/dev/null; then
    # Fall back to an existing empty-ish root so ART does not abort.
    export SYSTEM_EXT_ROOT=/data
fi
export SYSTEMSERVERCLASSPATH=/system/framework/services.jar:/system/framework/rollback-stub.jar:/system/framework/audio-stub.jar:/system/framework/org.lineageos.platform.jar:/system/framework/com.android.location.provider.jar:/apex/com.android.healthfitness/javalib/framework-healthfitness.jar:/apex/com.android.healthfitness/javalib/service-healthfitness.jar:/apex/com.android.art/javalib/service-art.jar:/apex/com.android.permission/javalib/service-permission.jar:/apex/com.android.adservices/javalib/service-adservices.jar:/apex/com.android.adservices/javalib/service-sdksandbox.jar:/apex/com.android.wifi/javalib/service-wifi.jar:/apex/com.android.os.statsd/javalib/service-statsd.jar:/apex/com.android.tethering/javalib/service-connectivity.jar:/apex/com.android.scheduling/javalib/service-scheduling.jar:/apex/com.android.profiling/javalib/service-profiling.jar:/apex/com.android.bt/javalib/service-bluetooth.jar:/apex/com.android.uwb/javalib/service-ranging.jar:/apex/com.android.uwb/javalib/service-uwb.jar:/apex/com.android.ondevicepersonalization/javalib/service-ondevicepersonalization.jar:/apex/com.android.appsearch/javalib/service-appsearch.jar:/apex/com.android.configinfrastructure/javalib/service-configinfrastructure.jar:/apex/com.android.crashrecovery/javalib/service-crashrecovery.jar:/apex/com.android.media/javalib/service-media-s.jar
/system/bin/servicemanager &
/system/bin/toybox sleep 1
# init normally owns the zygote sockets (/dev/socket/zygote and
# /dev/socket/usap_pool_primary) and passes them via ANDROID_SOCKET_*.
# zygote-launcher creates both listeners, exports the descriptors and
# execs app_process64 --zygote. It only preloads and waits for children,
# so starting it ahead of the system server is harmless.
/system/bin/zygote-launcher &
/system/bin/toybox sleep 1
# Writable /data scaffold. The guest root is RAM-backed, so it is rebuilt on
# every boot; PackageManager and installd only need the directories to exist.
# Android storage staging: Zygote's MountEmulatedStorage prepares
# /mnt/user/<id> and bind-mounts it over /storage before app specialization.
for d in expand user/0 user_de/0 pass_through/0 installer/0 androidwritable/0 asec; do
    /system/bin/toybox mkdir -p "/mnt/$d"
done
for d in dalvik-cache app user user/0 user_de user_de/0 \
         user/0/com.android.providers.settings \
         user_de/0/com.android.providers.settings \
         user/0/org.lineageos.lineagesettings \
         user_de/0/org.lineageos.lineagesettings \
         system system/users/0 misc misc/adb data misc_ce misc_de \
         mirror/data_ce/null/0 mirror/data_de/null/0 mirror/cur_profiles/0 mirror/ref_profiles \
         misc/installd misc/user/0 misc/user_de/0 misc/profiles/cur/0 misc/profiles/ref \
         local/tmp tombstones anr; do
    /system/bin/toybox mkdir -p "/data/$d"
done
for d in emulated/0 emulated/0/Android/obb emulated/0/Android/data self; do
    /system/bin/toybox mkdir -p "/storage/$d"
done
# Android 16 Zygote's app-data isolation looks for CE/DE/profile mirrors
# under the root-level /data_mirror mount, not /data/mirror.
for d in data_ce/null/0 data_de/null/0 cur_profiles/0 ref_profiles \
         misc_ce/null/0/sdksandbox misc_de/null/0/sdksandbox; do
    /system/bin/toybox mkdir -p "/data_mirror/$d"
done
for pkg in android.ext.services com.android.permissioncontroller com.android.systemui \
           com.android.launcher3 com.android.settings com.android.providers.settings \
           com.android.phone com.android.bluetooth com.android.nfc com.android.se \
           com.android.providers.media.module com.android.shell; do
    for d in "data_ce/null/0/$pkg" "data_de/null/0/$pkg" "cur_profiles/0/$pkg" "ref_profiles/$pkg"; do
        /system/bin/toybox mkdir -p "/data_mirror/$d"
    done
    for kind in obb data; do
        /system/bin/toybox mkdir -p "/mnt/pass_through/0/emulated/0/Android/$kind/$pkg"
        /system/bin/toybox mkdir -p "/storage/emulated/0/Android/$kind/$pkg"
    done
done

/system/bin/installd &
# init normally starts this lazy oneshot service when ART Service asks for the
# "artd" AIDL interface during boot dexopt. There is no init here, so start it
# unconditionally: system_server's UpdatePackagesIfNeeded otherwise parks in
# waitForService("artd") on the first boot.
/apex/com.android.art/bin/artd &
exec /system/bin/app_process64 -Xint -Ximage:/system/framework/boot.art -XjdwpProvider:none -Xmx1536m -Xms64m -XX:+DisableExplicitGC -Xhidden-api-policy:disabled -verbose:signals -classpath /system/framework/org.lineageos.platform.jar:/system/framework/rollback-stub.jar:/system/framework/audio-stub.jar:/system/framework/services.jar:/system/framework/com.android.location.provider.jar:/apex/com.android.healthfitness/javalib/framework-healthfitness.jar:/apex/com.android.healthfitness/javalib/service-healthfitness.jar:/apex/com.android.art/javalib/service-art.jar:/apex/com.android.permission/javalib/service-permission.jar:/apex/com.android.adservices/javalib/service-adservices.jar:/apex/com.android.adservices/javalib/service-sdksandbox.jar:/apex/com.android.wifi/javalib/service-wifi.jar:/apex/com.android.os.statsd/javalib/service-statsd.jar:/apex/com.android.tethering/javalib/service-connectivity.jar:/apex/com.android.scheduling/javalib/service-scheduling.jar:/apex/com.android.profiling/javalib/service-profiling.jar:/apex/com.android.bt/javalib/service-bluetooth.jar:/apex/com.android.uwb/javalib/service-ranging.jar:/apex/com.android.uwb/javalib/service-uwb.jar:/apex/com.android.ondevicepersonalization/javalib/service-ondevicepersonalization.jar:/apex/com.android.appsearch/javalib/service-appsearch.jar:/apex/com.android.configinfrastructure/javalib/service-configinfrastructure.jar:/apex/com.android.crashrecovery/javalib/service-crashrecovery.jar:/apex/com.android.media/javalib/service-media-s.jar /system/bin com.android.server.SystemServer
