/* LINK/SIZE ONLY. 0x50000000 is deliberately outside supported D121 image RAM.
   This is NOT a boot layout and must never be uploaded. */
OUTPUT_ARCH(riscv)
ENTRY(_start)
EXTERN(_start)
PROVIDE(d121_board_pre_init = d121_default_pre_init);
MEMORY { MEASUREMENT (rwx) : ORIGIN = 0x50000000, LENGTH = 16M }
SECTIONS {
    .text : ALIGN(4) { KEEP(*(.text.entry)); *(.text .text.*); } > MEASUREMENT
    .vectors : ALIGN(64) { KEEP(*(.vectors)); } > MEASUREMENT
    .rodata : ALIGN(4) {
        KEEP(*(.weirdo.board)); *(.rodata .rodata.* .srodata .srodata.*);
        . = ALIGN(4);
        __preinit_array_start = .; KEEP(*(.preinit_array .preinit_array.*));
        __preinit_array_end = .;
        __init_array_start = .;
        KEEP(*(SORT_BY_INIT_PRIORITY(.init_array.*))); KEEP(*(.init_array));
        __init_array_end = .;
    } > MEASUREMENT
    .data : ALIGN(4) {
        __global_pointer$ = . + 0x800;
        *(.data .data.* .sdata .sdata.*); . = ALIGN(4);
    } > MEASUREMENT
    __image_end = .;
    .bss (NOLOAD) : ALIGN(4) {
        __bss_start = .; *(.bss .bss.* .sbss .sbss.* COMMON);
        . = ALIGN(4); __bss_end = .;
    } > MEASUREMENT
    .stack (NOLOAD) : ALIGN(16) {
        __stack_bottom = .; . += 16384; __stack_top = .;
    } > MEASUREMENT
    /DISCARD/ : { *(.eh_frame .eh_frame_hdr); }
}
