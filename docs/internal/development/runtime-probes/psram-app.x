/* Internal fixed-layout test only, not a public application format. */
OUTPUT_ARCH(riscv)
ENTRY(app_entry)
MEMORY { APP (rwx) : ORIGIN = 0x40010000, LENGTH = 64K }
SECTIONS {
    .text : { KEEP(*(.text.entry)); *(.text .text.*); } > APP
    .rodata : ALIGN(4) { *(.rodata .rodata.* .srodata .srodata.*); } > APP
    .data : ALIGN(4) { *(.data .data.* .sdata .sdata.*); } > APP
    __global_pointer$ = ORIGIN(APP) + 0x800;
    .bss (NOLOAD) : ALIGN(4) {
        *(.bss .bss.* .sbss .sbss.* COMMON);
    } > APP
    ASSERT(. <= ORIGIN(APP) + LENGTH(APP), "PSRAM probe exceeds reserved image region")
    ASSERT(app_entry == ORIGIN(APP), "PSRAM probe entry moved")
    /DISCARD/ : { *(.eh_frame .eh_frame_hdr); }
}
