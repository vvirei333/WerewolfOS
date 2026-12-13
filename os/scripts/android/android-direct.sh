#!/system/bin/sh
# Direct (non-zygote) launch. ZygoteInit is what normally reads
# SYSTEMSERVERCLASSPATH; RuntimeInit only gets the ART `-classpath` option,
# so the whole system-server path must be spelled out here. service-art.jar
# holds com.android.server.art.ArtModuleServiceInitializer.
#
# ART derives odex paths for jars loaded from an APEX via GetSystemExtRoot(),
# which aborts unless /system_ext (or $SYSTEM_EXT_ROOT) exists. This image has
# no /system_ext mount yet, so point it at /system; the odex is only a cache
# hint and the runtime falls back to the dex.
export SYSTEM_EXT_ROOT=/system
export SYSTEMSERVERCLASSPATH=/system/framework/services.jar:/system/framework/com.android.location.provider.jar:/apex/com.android.art/javalib/service-art.jar
/system/bin/servicemanager &
/system/bin/toybox sleep 1
exec /system/bin/app_process64 -Ximage:/system/framework/arm64/boot.art -XjdwpProvider:none -Xgc:MS -XX:+DisableExplicitGC -Xhidden-api-policy:disabled -verbose:signals -classpath /system/framework/services.jar:/system/framework/com.android.location.provider.jar:/apex/com.android.art/javalib/service-art.jar /system/bin com.android.server.SystemServer
