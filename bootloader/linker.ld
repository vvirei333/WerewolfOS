/* silverboot: Linux arm64 Image layout, loaded by ABL/QEMU/UEFI.
 * The container is appended after the image file by tools/mkcontainer.py. */
ENTRY(_start)

SECTIONS
{
    . = 0x40000000;
    .text : { *(.text.boot) *(.text .text.*) }
    .rodata : { *(.rodata .rodata.*) }
    .data : { *(.data .data.*) }
    .bss : { *(.bss .bss.*) *(COMMON) }

    /* Make the stack part of the file image so the appended container starts
     * after it and never overlaps the stack. */
    . = ALIGN(16);
    .stack : {
        __stack_bottom = .;
        . += 0x10000;
        __stack_top = .;
    }

    . = ALIGN(16);
    __image_end = .;
}
