/* CH32X035 whole-chip layout for the size prototype. */
OUTPUT_ARCH(riscv)
ENTRY(reset_handler)
MEMORY {
  FLASH (rx) : ORIGIN = 0x00000000, LENGTH = 63488
  RAM (rwx) : ORIGIN = 0x20000000, LENGTH = 20K
}
SECTIONS {
    .text : ALIGN(4) { KEEP(*(.vectors)) KEEP(*(.reset)) *(.text .text.*); } > FLASH
    .rodata : ALIGN(4) { *(.rodata .rodata.* .srodata .srodata.*); . = ALIGN(4); } > FLASH
    .data : ALIGN(4) { _sdata = .; __global_pointer$ = . + 0x800; *(.data .data.* .sdata .sdata.*); . = ALIGN(4); _edata = .; } > RAM AT> FLASH
    _sidata = LOADADDR(.data);
    .bss (NOLOAD) : ALIGN(4) { _sbss = .; *(.bss .bss.* .sbss .sbss.* COMMON); . = ALIGN(4); _ebss = .; } > RAM
    _stack_top = ORIGIN(RAM) + LENGTH(RAM);
    /DISCARD/ : { *(.eh_frame .eh_frame_hdr .riscv.attributes) }
}
