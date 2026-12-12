#!/system/bin/sh
# Run after `linuxrun /system/bin/zygote-socket`: the helper has created the
# two zygote sockets on fds 3 and 4 and re-execed the shell with the kernel's
# linuxrun environment (LD_PRELOAD, BOOTCLASSPATH, ANDROID_*).
export ANDROID_SOCKET_zygote=3
export ANDROID_SOCKET_usap_pool_primary=4
export SYSTEMSERVERCLASSPATH=/system/framework/services.jar
exec /system/bin/app_process64 \
    -Xzygote \
    -Ximage:/system/framework/arm64/boot.art \
    -XjdwpProvider:none \
    -Xgc:MS \
    -XX:+DisableExplicitGC \
    -Xhidden-api-policy:disabled \
    -verbose:signals \
    /system/bin --zygote --nice-name=zygote64 --start-system-server "$@"
