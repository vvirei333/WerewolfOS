/*
 * Minimal stderr logging shim for the Silver bring-up image.
 *
 * Android code logs through liblog, which sends records to logd over a
 * socket. There is no init and no logd here, so ALOGE/LOG_ALWAYS_FATAL
 * messages vanish and a failure looks like a silent exit. This preload
 * answers the exported logging entry points and writes them to fd 2
 * (the console), keeping the original text visible.
 *
 * Freestanding except for write(2) and vsnprintf(3), which resolve from the
 * bionic libc that the host process already loaded.
 */
typedef unsigned long size_t;
typedef __builtin_va_list va_list;

extern long write(int fd, const void *buffer, size_t count);
extern int vsnprintf(char *out, size_t size, const char *format, va_list args);

static size_t text_len(const char *text) {
    size_t n = 0;
    if (text == 0) return 0;
    while (text[n] != 0) n++;
    return n;
}

static void emit(const char *tag, const char *message) {
    write(2, "log: ", 5);
    if (tag != 0) {
        write(2, tag, text_len(tag));
        write(2, ": ", 2);
    }
    write(2, message, text_len(message));
    write(2, "\n", 1);
}

static void emit_format(const char *tag, const char *format, va_list args) {
    char message[768];
    int written = vsnprintf(message, sizeof message, format, args);
    if (written < 0) return;
    if ((size_t)written >= sizeof message) written = sizeof message - 1;
    message[written] = 0;
    emit(tag, message);
}

static void emit_backtrace(void);

static int text_has(const char *text, const char *needle) {
    if (text == 0 || needle == 0) return 0;
    size_t needle_len = text_len(needle);
    for (size_t index = 0; text[index] != 0; index++) {
        size_t inner = 0;
        while (inner < needle_len && text[index + inner] == needle[inner]) inner++;
        if (inner == needle_len) return 1;
    }
    return 0;
}

__attribute__((visibility("default")))
static void maybe_fatal(int priority, const char *text) {
    if (priority == 7 || text_has(text, "Invalid monitor") || text_has(text, "Check failed")) {
        write(2, "log: fatal backtrace\n", 21);
        emit_backtrace();
    }
}

int __android_log_write(int priority, const char *tag, const char *text) {
    emit(tag, text);
    maybe_fatal(priority, text);
    return 1;
}

__attribute__((visibility("default")))
int __android_log_buf_write(int buffer, int priority, const char *tag, const char *text) {
    (void)buffer;
    return __android_log_write(priority, tag, text);
}

__attribute__((visibility("default")))
int __android_log_print(int priority, const char *tag, const char *format, ...) {
    va_list args;
    __builtin_va_start(args, format);
    emit_format(tag, format, args);
    __builtin_va_end(args);
    (void)priority;
    return 1;
}

__attribute__((visibility("default")))
int __android_log_vprint(int priority, const char *tag, const char *format, va_list args) {
    (void)priority;
    emit_format(tag, format, args);
    return 1;
}

extern void abort(void) __attribute__((noreturn));

__attribute__((visibility("default")))
void __android_log_assert(const char *condition, const char *tag, const char *format, ...) {
    if (condition != 0) {
        emit(tag, condition);
    }
    if (format != 0) {
        va_list args;
        __builtin_va_start(args, format);
        emit_format(tag, format, args);
        __builtin_va_end(args);
    }
    write(2, "log: fatal\n", 11);
    /* Android's __android_log_assert is noreturn and compilers emit code
     * immediately after the call (often a stack-protector or trap block).
     * Returning here made every assertion fall through into unrelated
     * instructions and look like stack corruption. */
    abort();
}

/*
 * New liblog logger ABI (Android 11+). libbase's LogMessage goes through
 * __android_log_write_log_message instead of __android_log_print, so the
 * old shims above never see a FATAL from libart/libbase. Defining the new
 * entry points keeps those messages on the console.
 */
struct silver_log_message {
    size_t struct_size;
    int buffer_id;
    int priority;
    const char *tag;
    const char *file;
    unsigned int line;
    const char *message;
};

static void emit_hex(unsigned long value) {
    static const char digits[] = "0123456789abcdef";
    char buffer[18];
    buffer[0] = '0';
    buffer[1] = 'x';
    for (int index = 0; index < 16; index++) {
        buffer[2 + index] = digits[(value >> (60 - index * 4)) & 0xf];
    }
    write(2, buffer, 18);
}

struct silver_phdr {
    unsigned int p_type;
    unsigned int p_flags;
    unsigned long long p_offset;
    unsigned long long p_vaddr;
    unsigned long long p_paddr;
    unsigned long long p_filesz;
    unsigned long long p_memsz;
    unsigned long long p_align;
};

struct silver_phdr_info {
    unsigned long long dlpi_addr;
    const char *dlpi_name;
    const struct silver_phdr *dlpi_phdr;
    unsigned short dlpi_phnum;
};

extern int dl_iterate_phdr(int (*callback)(struct silver_phdr_info *, unsigned long, void *),
                           void *data);

static unsigned long resolve_pc;

static int resolve_callback(struct silver_phdr_info *info, unsigned long size, void *data) {
    (void)size;
    (void)data;
    for (unsigned index = 0; index < info->dlpi_phnum; index++) {
        const struct silver_phdr *header = &info->dlpi_phdr[index];
        if (header->p_type != 1) continue;
        unsigned long long start = info->dlpi_addr + header->p_vaddr;
        if (resolve_pc >= start && resolve_pc < start + header->p_memsz) {
            write(2, " mod=", 5);
            if (info->dlpi_name != 0 && info->dlpi_name[0] != 0) {
                write(2, info->dlpi_name, text_len(info->dlpi_name));
            } else {
                write(2, "<main>", 6);
            }
            write(2, " off=", 5);
            emit_hex((unsigned long)(resolve_pc - start));
            return 1;
        }
    }
    return 0;
}

/* Walk the caller's frame-pointer chain when libbase reports a FATAL. The
 * ART abort path exits with status 1 without raising SIGABRT, so the kernel
 * never sees the dying stack; this is the only place it can be captured. */
static void emit_backtrace(void) {
    unsigned long *frame = (unsigned long *)__builtin_frame_address(0);
    for (int depth = 0; depth < 12; depth++) {
        write(2, "  bt", 4);
        char digit = (char)('0' + depth);
        write(2, &digit, 1);
        write(2, " pc=", 4);
        unsigned long next = frame[0];
        unsigned long pc = frame[1];
        emit_hex(pc);
        resolve_pc = pc;
        dl_iterate_phdr(resolve_callback, 0);
        write(2, "\n", 1);
        if (next <= (unsigned long)frame || next % 8 != 0) break;
        unsigned long *candidate = (unsigned long *)next;
        /* Only follow a plausible stack pointer inside the stack window. */
        if ((unsigned long)candidate < 0x200000000UL) break;
        frame = candidate;
    }
}

static void emit_message(const struct silver_log_message *message) {
    if (message == 0 || message->message == 0) return;
    write(2, "log: ", 5);
    if (message->tag != 0) {
        write(2, message->tag, text_len(message->tag));
        write(2, ": ", 2);
    }
    write(2, message->message, text_len(message->message));
    write(2, "\n", 1);
}

__attribute__((visibility("default")))
void __android_log_write_log_message(struct silver_log_message *message) {
    emit_message(message);
    if (message != 0) maybe_fatal(message->priority, message->message);
}

__attribute__((visibility("default")))
void __android_log_logd_logger(const struct silver_log_message *message) {
    emit_message(message);
    if (message != 0) maybe_fatal(message->priority, message->message);
}

__attribute__((visibility("default")))
void *__android_log_set_logger(void *logger) {
    (void)logger;
    return 0;
}
