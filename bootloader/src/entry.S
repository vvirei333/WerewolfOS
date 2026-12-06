    .section .text.boot
    .global _start
_start:
    /* ARM64 Image header (64 bytes): branch over it, magic at offset 56. */
    b       1f
    .word   0
    .quad   0              /* text_offset */
    .quad   0              /* image_size (filled by the packer if needed) */
    .quad   0              /* flags */
    .quad   0
    .quad   0
    .quad   0
    .word   0x644d5241     /* "ARM\x64" */
    .word   0
1:
    ldr     x1, =__stack_top
    mov     sp, x1
    mov     x19, x0        /* keep the DTB pointer */
    /* Rust may emit FP/SIMD moves (memcpy/memset). Unmask CPACR_EL1.FPEN
     * before any Rust code runs, or the first q-register access traps. */
    mov     x1, #(3 << 20)
    msr     cpacr_el1, x1
    isb
    bl      silverboot_entry
2:  wfe
    b       2b
