/*
 * SELinux status shim for the Silver bring-up image.
 *
 * The microkernel has no SELinux LSM: policy belongs to the Android userland.
 * Until a real policy engine exists, report a valid permissive status so
 * init/servicemanager/libbinder do not abort on selinux_status_open(), and
 * let every access check succeed. This is the EL0 equivalent of booting with
 * androidboot.selinux=permissive; the kernel is not taught about SELinux.
 */
typedef unsigned int u32;

int selinux_status_open(int fallback) {
    (void)fallback;
    return 0;
}

int selinux_status_getenforce(void) {
    return 0; /* permissive */
}

u32 selinux_status_policyload(void) {
    return 1;
}

int selinux_status_updated(void) {
    return 0;
}

void selinux_status_close(void) {
}

int is_selinux_enabled(void) {
    return 0;
}

int security_getenforce(void) {
    return 0;
}

int selinux_getenforce(int *enforce) {
    if (enforce != 0) *enforce = 0;
    return 0;
}

int selinux_check_access(const char *scon, const char *tcon, const char *tclass,
                         const char *perm, void *auditdata) {
    (void)scon; (void)tcon; (void)tclass; (void)perm; (void)auditdata;
    return 0;
}

int selinux_check_securetty_context(const char *tty_context) {
    (void)tty_context;
    return 0;
}

/* A valid-looking context string. Policy is not enforced, but code that
 * prints or frees the current context (servicemanager does) expects it. */
static const char kContext[] = "u:r:su:s0";

extern void *malloc(unsigned long size);
extern void free(void *pointer);

static char *context_copy(void) {
    unsigned long length = 0;
    while (kContext[length] != 0) length++;
    char *copy = (char *)malloc(length + 1);
    if (copy == 0) return 0;
    for (unsigned long index = 0; index <= length; index++) copy[index] = kContext[index];
    return copy;
}

int getcon(char **con) {
    if (con == 0) return -1;
    *con = context_copy();
    return *con == 0 ? -1 : 0;
}

int getcon_raw(char **con) {
    return getcon(con);
}

int getpidcon(int pid, char **con) {
    (void)pid;
    return getcon(con);
}

int getpidcon_raw(int pid, char **con) {
    return getpidcon(pid, con);
}

int getfilecon(const char *path, char **con) {
    (void)path;
    return getcon(con);
}

int getfilecon_raw(const char *path, char **con) {
    return getfilecon(path, con);
}

int lgetfilecon(const char *path, char **con) {
    return getfilecon(path, con);
}

void freecon(char *con) {
    if (con != 0) free(con);
}

int setcon(const char *context) {
    (void)context;
    return 0;
}
