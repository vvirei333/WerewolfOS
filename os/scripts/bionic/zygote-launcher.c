/*
 * Minimal stand-in for init's zygote sockets, for the Silver bring-up.
 *
 * Android's ZygoteServer expects init to create two AF_UNIX sockets named
 * "zygote" and "usap_pool_primary" (filesystem entries under /dev/socket,
 * passed as ANDROID_SOCKET_<name> file descriptors). There is no init in
 * this guest, so this freestanding launcher:
 *
 *   1. creates + binds + listens the two sockets,
 *   2. appends ANDROID_SOCKET_zygote and ANDROID_SOCKET_usap_pool_primary
 *      to the inherited environment,
 *   3. execve()s app_process64 in --zygote --enable-lazy-preload mode.
 *
 * The kernel matches filesystem AF_UNIX names by bytes in its socket
 * registry, so the paths do not have to exist on disk; what matters is
 * that the client (ZygoteProcess, Namespace.RESERVED) uses the same
 * strings.
 *
 * Freestanding: no libc, no allocation. Build with
 * scripts/bionic/build-zygote-launcher.sh.
 */

typedef unsigned long u64;
typedef long i64;

struct sockaddr_un {
    unsigned short sun_family;
    char sun_path[108];
};

static inline long sys3(long number, long a0, long a1, long a2) {
    register long x8 __asm__("x8") = number;
    register long x0 __asm__("x0") = a0;
    register long x1 __asm__("x1") = a1;
    register long x2 __asm__("x2") = a2;
    __asm__ volatile("svc #0" : "+r"(x0) : "r"(x1), "r"(x2), "r"(x8) : "memory");
    return x0;
}

static inline void sys_exit(long status) {
    register long x8 __asm__("x8") = 93;
    register long x0 __asm__("x0") = status;
    __asm__ volatile("svc #0" : : "r"(x0), "r"(x8) : "memory");
    __builtin_unreachable();
}

#define SYS_SOCKET 198
#define SYS_BIND 200
#define SYS_LISTEN 201
#define SYS_EXECVE 221
#define SYS_WRITE 64
#define AF_UNIX 1
#define SOCK_STREAM 1

static int str_len(const char *s) {
    int n = 0;
    while (s[n]) n++;
    return n;
}

static void write_str(const char *s) {
    sys3(SYS_WRITE, 2, (long)s, str_len(s));
}

/* Builds a sockaddr_un with `family + path + NUL`, returns its length. */
static void make_addr(struct sockaddr_un *addr, const char *path) {
    for (unsigned i = 0; i < sizeof(*addr); i++) ((char *)addr)[i] = 0;
    addr->sun_family = AF_UNIX;
    int i = 0;
    while (path[i] && i < (int)sizeof(addr->sun_path) - 1) {
        addr->sun_path[i] = path[i];
        i++;
    }
    addr->sun_path[i] = 0;
}

static int make_listener(const char *path) {
    struct sockaddr_un addr;
    make_addr(&addr, path);
    long fd = sys3(SYS_SOCKET, AF_UNIX, SOCK_STREAM, 0);
    if (fd < 0) {
        write_str("zygote-launcher: socket failed\r\n");
        return -1;
    }
    if (sys3(SYS_BIND, fd, (long)&addr, sizeof(addr)) < 0) {
        write_str("zygote-launcher: bind failed\r\n");
        return -1;
    }
    if (sys3(SYS_LISTEN, fd, 8, 0) < 0) {
        write_str("zygote-launcher: listen failed\r\n");
        return -1;
    }
    return (int)fd;
}

/* Decimal formatting without libc. */
static void format_env(char *out, const char *prefix, int value) {
    int at = 0;
    while (prefix[at]) {
        out[at] = prefix[at];
        at++;
    }
    char digits[12];
    int n = 0;
    if (value == 0) {
        digits[n++] = '0';
    } else {
        while (value > 0) {
            digits[n++] = (char)('0' + value % 10);
            value /= 10;
        }
    }
    while (n > 0) out[at++] = digits[--n];
    out[at] = 0;
}

extern void zygote_start(void *stack) __attribute__((noreturn, used));

void zygote_start(void *stack) {
    u64 *sp = (u64 *)stack;
    long argc = (long)sp[0];
    char **argv_in = (char **)&sp[1];
    char **envp_in = &argv_in[argc + 1];

    int env_count = 0;
    while (envp_in[env_count] && env_count < 512) env_count++;

    int zygote_fd = make_listener("/dev/socket/zygote");
    int usap_fd = make_listener("/dev/socket/usap_pool_primary");
    if (zygote_fd < 0 || usap_fd < 0) sys_exit(127);

    static char zygote_env[64];
    static char usap_env[64];
    format_env(zygote_env, "ANDROID_SOCKET_zygote=", zygote_fd);
    format_env(usap_env, "ANDROID_SOCKET_usap_pool_primary=", usap_fd);

    static char *envp_out[520];
    for (int i = 0; i < env_count; i++) envp_out[i] = envp_in[i];
    envp_out[env_count] = zygote_env;
    envp_out[env_count + 1] = usap_env;
    envp_out[env_count + 2] = 0;

    static char *argv_out[] = {
        /* argv[0] must be an existing path: with no /proc the bionic
         * GetExecutablePath() falls back to stat(argv[0]). */
        (char *)"/system/bin/app_process64",
        (char *)"-Xint",
        (char *)"-Xzygote",
        (char *)"-Ximage:/system/framework/boot.art",
        (char *)"-XjdwpProvider:none",
        /* app_main skips one "parent dir" argument before it starts
         * looking at --zygote, exactly like init's zygote service line. */
        (char *)"/system/bin",
        (char *)"--zygote",
        (char *)"--enable-lazy-preload",
        0,
    };
    sys3(SYS_EXECVE, (long)"/system/bin/app_process64", (long)argv_out, (long)envp_out);
    write_str("zygote-launcher: execve failed\r\n");
    sys_exit(127);
}

__asm__(
    ".global _start\n"
    "_start:\n"
    "  mov x0, sp\n"
    "  bl zygote_start\n"
    "  brk #0\n");
