/* Internal second-stage layout. PSRAM must already be initialized by the loader.
   The normal SRAM linker/packer remain unchanged. */
OUTPUT_ARCH(riscv)
ENTRY(_start)
EXTERN(_start)
PROVIDE(d121_board_pre_init = d121_default_pre_init);
__psram_application_contract = 0x57504131;
MEMORY { PSRAM (rwx) : ORIGIN = 0x40010000, LENGTH = 4M - 64K }
PHDRS { image PT_LOAD FLAGS(7); stack PT_LOAD FLAGS(6); }
SECTIONS {
    .text : ALIGN(4) {
        __image_start = .;
        KEEP(*(.text.entry)); *(.text .text.*);
    } > PSRAM :image
    .vectors : ALIGN(64) { KEEP(*(.vectors)); } > PSRAM :image
    .rodata : ALIGN(4) {
        KEEP(*(.weirdo.board)); *(.rodata .rodata.* .srodata .srodata.*);
        . = ALIGN(4);
        __preinit_array_start = .; KEEP(*(.preinit_array .preinit_array.*));
        __preinit_array_end = .;
        __init_array_start = .;
        KEEP(*(SORT_BY_INIT_PRIORITY(.init_array.*))); KEEP(*(.init_array));
        __init_array_end = .;
    } > PSRAM :image
    .data : ALIGN(4) {
        __global_pointer$ = . + 0x800;
        __global_pointer = __global_pointer$;
        *(.data .data.* .sdata .sdata.*);
        /* Static weak references can create a GOT. Keep its initialized
           words in the image so the stack remains a separate NOLOAD segment. */
        *(.got .got.*);
        . = ALIGN(4);
    } > PSRAM :image
    __image_end = .;
    .bss (NOLOAD) : ALIGN(4) {
        __bss_start = .; *(.bss .bss.* .sbss .sbss.* COMMON);
        . = ALIGN(4); __bss_end = .; __application_end = .;
    } > PSRAM :image
    .stack MAX(ALIGN(__bss_end, 64), ALIGN(__global_pointer$ + 16, 64)) (NOLOAD) : {
        __stack_bottom = .; . += 16384; __stack_top = .;
    } > PSRAM :stack
    /DISCARD/ : { *(.eh_frame .eh_frame_hdr); }
}
