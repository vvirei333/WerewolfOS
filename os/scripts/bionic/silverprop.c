/*
 * Minimal Android property shim for the Silver bionic bring-up image.
 *
 * There is no init and no logd/servicemanager yet, so bionic's shared
 * property area is never created. libbinder then blocks forever waiting
 * for "servicemanager.ready" to become "true". This preloadable library
 * answers the properties the staged runtime waits on and, for everything
 * else, falls back to the image's /system/build.prop (read with raw
 * syscalls, because this file is freestanding).
 *
 * The hardcoded entries intentionally override build.prop: dex2oat is
 * preloaded with this shim to report ro.dalvik.vm.enable_uffd_gc=false,
 * which is what makes it emit a boot image for a read-barrier runtime.
 *
 * It is deliberately freestanding: no libc, no allocation.
 * Build with `scripts/bionic/build-silverprop.sh`.
 */

typedef unsigned int u32;
typedef unsigned long u64;
typedef long i64;

struct prop_info;

struct entry {
    const char *name;
    const char *value;
};

static const struct entry entries[] = {
    { "servicemanager.ready", "true" },
    // libbinder's unified backend only asks the ProcessState for a context
    // object when an out-of-process servicemanager is expected. silverboot
    // points ProcessState at /dev/binder, so this is the kernel path.
    { "servicemanager.installed", "true" },
    // What init would set from the build fingerprint. The runtime reads these
    // before parsing its own arguments: the ABI list decides which native
    // library directories it accepts, and the SDK level gates API behaviour.
    { "ro.product.cpu.abilist64", "arm64-v8a" },
    { "ro.product.cpu.abilist32", "" },
    { "ro.product.cpu.abilist", "arm64-v8a" },
    { "ro.product.cpu.abi", "arm64-v8a" },
    { "ro.build.version.sdk", "36" },
    // libcutils' ashmem layer only takes the memfd path when the device is
    // treblelized and sys.use_memfd is true; otherwise it opens
    // /dev/ashmem<boot_id>, which this kernel does not provide. The GSI's
    // ApplicationSharedMemory creates a region at system_server startup.
    { "ro.treble.enabled", "true" },
    { "sys.use_memfd", "true" },
    // Build.VERSION.SDK_FULL is parsed as major.minor: it must match the
    // GSI's value ("36.1"), not the SDK_INT_INT style "36.0.0".
    { "ro.build.version.sdk_full", "36.1" },
    { "ro.build.version.release", "16" },
    { "ro.build.version.codename", "REL" },
    { "ro.build.type", "userdebug" },
    { "ro.build.tags", "test-keys" },
    { "ro.debuggable", "1" },
    // Emulated bring-up is far slower than a device (single vCPU, no JIT).
    // Watchdog's 60 s boot timeout fires while SystemConfig is still parsing
    // XML, then the thread-dump allocation runs into the per-task frame
    // limit. Android itself uses this multiplier for slow emulators.
    { "ro.hw_timeout_multiplier", "10" },
    { "ro.zygote", "zygote64" },
    // QEMU has no vendor EGL/GLES driver; libEGL calls LOG(FATAL) when the
    // loader finds no implementation, so keep zygote from preloading one.
    { "ro.zygote.disable_gl_preload", "1" },
    // The USAP pool forks children through the same clone path the
    // kernel cannot model yet; each refill spins up three doomed
    // processes. Zygote runs fine without unspecialized app processes.
    { "dalvik.vm.usap_pool_enabled", "false" },
    { "persist.device_config.runtime_native.usap_pool_enabled", "false" },
    // The GSI runs with a boot image compiled for the plain CC collector;
    // userfaultfd is not implemented by the kernel, so ART must not select
    // the UFFD GC (it aborts when configured true).
    { "ro.dalvik.vm.enable_uffd_gc", "false" },
    { "dalvik.vm.usejit", "false" },
    // Standalone system-server jars that live under /apex (Bluetooth,
    // connectivity, statsd, scheduling, ...) may only get a runtime
    // ClassLoader when Zygote pre-created it from
    // STANDALONE_SYSTEMSERVER_JARS. The direct launch has no zygote fork, so
    // SystemServerClassLoaderFactory rejected the first such jar with
    // "Creating a ClassLoader from /apex/com.android.bt/... is not allowed".
    // Profiling mode is the one supported escape hatch in that check.
    { "dalvik.vm.profilesystemserver", "true" },
    // The runtime here is interpreter-only (-Xint); compiled code is never
    // used and would take hours to produce on a single emulated vCPU. ART
    // Service's "skip" filter means "do not invoke dex2oat", so boot dexopt
    // and background dexopt become no-ops instead of blocking the boot.
    { "pm.dexopt.first-boot", "skip" },
    { "pm.dexopt.boot-after-ota", "skip" },
    { "pm.dexopt.boot-after-mainline-update", "skip" },
    { "pm.dexopt.bg-dexopt", "skip" },
    // Empty: run from the boot class path dex files instead of a boot image.
    // Images compiled off-device by another ART build can corrupt the heap
    // (forwarding-address/monitor-state failures), so the bring-up default
    // is the image-less path. Set this back to the image path to use one.
    { "dalvik.vm.boot-image", "" },
    { "dalvik.vm.isa.arm64.variant", "generic" },
    { "dalvik.vm.isa.arm64.features", "default" },
    { "dalvik.vm.heapsize", "512m" },
    { "dalvik.vm.heapstartsize", "16m" },
    { "dalvik.vm.heapgrowthlimit", "256m" },
    { "dalvik.vm.image-dex2oat-Xmx", "64m" },
    { "dalvik.vm.dex2oat64.enabled", "true" },
};

#define ENTRY_COUNT (sizeof(entries) / sizeof(entries[0]))

/* /system/build.prop is a few KiB on a GSI; leave generous headroom. */
#define PROP_STORE_BYTES (64 * 1024)
#define BP_MAX_ENTRIES 1024

static char prop_store[PROP_STORE_BYTES];
static const char *bp_names[BP_MAX_ENTRIES];
static const char *bp_values[BP_MAX_ENTRIES];
static u32 bp_count;

/* One token per known property: callers treat a non-null prop_info* as
 * "found" and the callback maps the token back to the real name/value. */
static char tokens[ENTRY_COUNT];
static char bp_tokens[BP_MAX_ENTRIES];

static int str_eq(const char *a, const char *b) {
    while (*a != 0 && *b != 0) {
        if (*a != *b) return 0;
        a++;
        b++;
    }
    return *a == *b;
}

static u64 sys_call3(u64 number, u64 a0, u64 a1, u64 a2) {
    register u64 x8 __asm__("x8") = number;
    register u64 x0 __asm__("x0") = a0;
    register u64 x1 __asm__("x1") = a1;
    register u64 x2 __asm__("x2") = a2;
    __asm__ volatile("svc #0"
                     : "+r"(x0)
                     : "r"(x1), "r"(x2), "r"(x8)
                     : "memory");
    return x0;
}

#define SYS_CLOSE 57
#define SYS_READ 63
#define SYS_OPENAT 56
#define AT_FDCWD ((u64)-100)

static void load_build_prop(void) {
    static int loaded;
    if (loaded) return;
    loaded = 1;

    i64 fd = (i64)sys_call3(SYS_OPENAT, AT_FDCWD,
                            (u64)(unsigned long)"/system/build.prop", 0);
    if (fd < 0) return;
    i64 got = (i64)sys_call3(SYS_READ, (u64)fd, (u64)(unsigned long)prop_store,
                             PROP_STORE_BYTES - 1);
    sys_call3(SYS_CLOSE, (u64)fd, 0, 0);
    if (got <= 0) return;
    prop_store[got] = 0;

    char *p = prop_store;
    while (*p != 0) {
        char *line = p;
        while (*p != 0 && *p != '\n') p++;
        if (*p == '\n') {
            *p = 0;
            p++;
        }
        u32 length = 0;
        while (line[length] != 0) length++;
        while (length > 0 && (line[length - 1] == '\r' || line[length - 1] == ' ')) {
            line[--length] = 0;
        }
        if (line[0] == 0 || line[0] == '#') continue;
        char *eq = line;
        while (*eq != 0 && *eq != '=') eq++;
        if (*eq != '=') continue;
        *eq = 0;
        if (bp_count >= BP_MAX_ENTRIES) break;
        bp_names[bp_count] = line;
        bp_values[bp_count] = eq + 1;
        bp_count++;
    }
}

static const char *find_value(const char *name) {
    for (u32 i = 0; i < ENTRY_COUNT; i++) {
        if (str_eq(name, entries[i].name)) return entries[i].value;
    }
    load_build_prop();
    for (u32 i = 0; i < bp_count; i++) {
        if (str_eq(name, bp_names[i])) return bp_values[i];
    }
    return 0;
}

__attribute__((visibility("default")))
const struct prop_info *__system_property_find(const char *name) {
    if (name == 0) return 0;
    for (u32 i = 0; i < ENTRY_COUNT; i++) {
        if (str_eq(name, entries[i].name)) return (const struct prop_info *)&tokens[i];
    }
    load_build_prop();
    for (u32 i = 0; i < bp_count; i++) {
        if (str_eq(name, bp_names[i])) return (const struct prop_info *)&bp_tokens[i];
    }
    return 0;
}

__attribute__((visibility("default")))
int __system_property_get(const char *name, char *value) {
    if (value == 0) return 0;
    const char *found = name != 0 ? find_value(name) : 0;
    if (found == 0) {
        value[0] = 0;
        return 0;
    }
    int n = 0;
    while (found[n] != 0) {
        value[n] = found[n];
        n++;
    }
    value[n] = 0;
    return n;
}

typedef void (*read_cb)(void *cookie, const char *name, const char *value, u32 serial);

__attribute__((visibility("default")))
void __system_property_read_callback(const struct prop_info *pi, read_cb cb, void *cookie) {
    if (pi == 0 || cb == 0) return;
    const char *base = (const char *)tokens;
    const char *at = (const char *)pi;
    if (at >= base && at < base + ENTRY_COUNT) {
        u32 index = (u32)(at - base);
        cb(cookie, entries[index].name, entries[index].value, 1);
        return;
    }
    const char *bp_base = (const char *)bp_tokens;
    if (at >= bp_base && at < bp_base + BP_MAX_ENTRIES) {
        u32 index = (u32)(at - bp_base);
        if (index < bp_count) {
            cb(cookie, bp_names[index], bp_values[index], 1);
        }
    }
}

__attribute__((visibility("default")))
u32 __system_property_serial(const struct prop_info *pi) {
    (void)pi;
    return 1;
}

__attribute__((visibility("default")))
u32 __system_property_area_serial(void) {
    return 1;
}

__attribute__((visibility("default")))
int __system_property_set(const char *key, const char *value) {
    (void)key;
    (void)value;
    return 0;
}

__attribute__((visibility("default")))
int __system_property_wait(const struct prop_info *pi, u32 old_serial,
                           u32 *new_serial_ptr, const void *timeout) {
    (void)pi;
    (void)old_serial;
    (void)timeout;
    if (new_serial_ptr != 0) *new_serial_ptr = 1;
    return 1;
}

__attribute__((visibility("default")))
int __system_property_wait_any(u32 old_serial, const struct prop_info *const *pi,
                               u32 *new_serial_ptr, const void *timeout) {
    (void)old_serial;
    (void)pi;
    (void)timeout;
    if (new_serial_ptr != 0) *new_serial_ptr = 1;
    return 1;
}
