/* AIC header occupies 0x30043000..0x300430ff; payload executes in SRAM.
   Preserve the first 12 KiB for ROM use. No initialized PSRAM is required. */
OUTPUT_ARCH(riscv)
ENTRY(_start)
EXTERN(_start)
PROVIDE(d121_board_pre_init = d121_default_pre_init);
MEMORY {{ SRAM (rwx) : ORIGIN = 0x30043100, LENGTH = 0x4f00 }}
SECTIONS {{
    .text : ALIGN(4) {{
        KEEP(*(.text.entry));
        *(.text .text.*);
    }} > SRAM
    .vectors : ALIGN(64) {{ KEEP(*(.vectors)); }} > SRAM
    .rodata : ALIGN(4) {{
        KEEP(*(.weirdo.board)); *(.rodata .rodata.* .srodata .srodata.*);
        . = ALIGN(4);
        __preinit_array_start = .;
        KEEP(*(.preinit_array .preinit_array.*));
        __preinit_array_end = .;
        __init_array_start = .;
        KEEP(*(SORT_BY_INIT_PRIORITY(.init_array.*)));
        KEEP(*(.init_array));
        __init_array_end = .;
    }} > SRAM
    .data : ALIGN(4) {{
        __global_pointer$ = . + 0x800;
        *(.data .data.* .sdata .sdata.*);
        . = ALIGN(4);
    }} > SRAM
    __image_end = .;
    .bss (NOLOAD) : ALIGN(4) {{
        __bss_start = .;
        *(.bss .bss.* .sbss .sbss.* COMMON);
        . = ALIGN(4);
        __bss_end = .;
    }} > SRAM
    .heap (NOLOAD) : ALIGN(16) {{ __heap_start = .; . += {heap_size}; __heap_end = .; }} > SRAM
    __stack_top = ORIGIN(SRAM) + LENGTH(SRAM);
    __stack_bottom = __stack_top - {stack_size};
    /* Leave space for AIC payload alignment and its trailing MD5. */
    ASSERT(__image_end + 272 <= __stack_bottom, "AIC payload overlaps stack")
    ASSERT(__bss_end <= __stack_bottom, "Firmware needs more than SRAM budget")
    ASSERT(__heap_end <= __stack_bottom, "Heap overlaps stack")
    /DISCARD/ : {{ *(.eh_frame .eh_frame_hdr); }}
}}
