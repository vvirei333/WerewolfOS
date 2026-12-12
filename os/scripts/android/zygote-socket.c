/* Creates the two AF_UNIX listening sockets Android's zygote expects, parks
 * them on fd 3/4, then re-execs /system/bin/sh with the *inherited*
 * environment (the kernel's linuxrun environment carries LD_PRELOAD,
 * BOOTCLASSPATH and ANDROID_*). The script supplies the fd numbers. */
typedef unsigned long u64;
typedef long i64;

static i64 syscall6(i64 n, i64 a, i64 b, i64 c, i64 d, i64 e, i64 f) {
    register i64 x8 __asm__("x8") = n;
    register i64 x0 __asm__("x0") = a;
    register i64 x1 __asm__("x1") = b;
    register i64 x2 __asm__("x2") = c;
    register i64 x3 __asm__("x3") = d;
    register i64 x4 __asm__("x4") = e;
    register i64 x5 __asm__("x5") = f;
    __asm__ volatile("svc #0"
                     : "+r"(x0)
                     : "r"(x8), "r"(x1), "r"(x2), "r"(x3), "r"(x4), "r"(x5)
                     : "memory", "cc");
    return x0;
}

#define SYS_CLOSE 57
#define SYS_DUP3 24
#define SYS_SOCKET 198
#define SYS_BIND 200
#define SYS_LISTEN 201
#define SYS_EXECVE 221
#define SYS_EXIT 93

struct sockaddr_un {
    unsigned short sun_family;
    char sun_path[108];
};

/* Bind in the filesystem namespace: android_get_control_socket compares
 * getsockname() against ANDROID_SOCKET_DIR "/" name, so an abstract name is
 * rejected even though Java reads the fd from the environment. The kernel
 * does not require the directory to exist for the registry entry. */
static int make_socket(const char *name, unsigned length) {
    int fd = (int)syscall6(SYS_SOCKET, 1, 1, 0, 0, 0, 0);
    if (fd < 0) return fd;
    struct sockaddr_un address;
    unsigned char *bytes = (unsigned char *)&address;
    for (unsigned i = 0; i < sizeof address; i++) bytes[i] = 0;
    address.sun_family = 1;
    for (unsigned i = 0; i < length; i++) address.sun_path[i] = name[i];
    address.sun_path[length] = 0;
    if (syscall6(SYS_BIND, fd, (i64)&address, 2 + length + 1, 0, 0, 0) < 0) {
        syscall6(SYS_CLOSE, fd, 0, 0, 0, 0, 0);
        return -1;
    }
    syscall6(SYS_LISTEN, fd, 4, 0, 0, 0, 0);
    return fd;
}

static int move_to(int fd, int target) {
    if (fd < 0) return fd;
    if (fd == target) return target;
    i64 result = syscall6(SYS_DUP3, fd, target, 0, 0, 0, 0);
    syscall6(SYS_CLOSE, fd, 0, 0, 0, 0, 0);
    return result < 0 ? -1 : target;
}

static const char zygote_name[] = "/dev/socket/zygote";
static const char usap_name[] = "/dev/socket/usap_pool_primary";

__attribute__((used)) void cmain(u64 *stack) {
    i64 argc = (i64)stack[0];
    char **argv = (char **)(stack + 1);
    char **envp = argv + argc + 1;

    if (move_to(make_socket(zygote_name, sizeof(zygote_name) - 1), 3) < 0 ||
        move_to(make_socket(usap_name, sizeof(usap_name) - 1), 4) < 0) {
        syscall6(SYS_EXIT, 2, 0, 0, 0, 0, 0);
    }

    static char *sh_argv[] = {"/system/bin/sh", "/system/bin/zygote-socket.sh", 0};
    syscall6(SYS_EXECVE, (i64)sh_argv[0], (i64)sh_argv, (i64)envp, 0, 0, 0);
    syscall6(SYS_EXIT, 127, 0, 0, 0, 0, 0);
    for (;;) { }
}

__attribute__((naked)) void _start(void) {
    __asm__ volatile("mov x0, sp\n\t"
                     "b cmain\n\t");
}
