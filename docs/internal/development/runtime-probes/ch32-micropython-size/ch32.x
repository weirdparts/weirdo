/* SIZE MEASUREMENT ONLY. CH32X035 addresses with an oversized FLASH region so an
   overflow is measured rather than fatal. No startup code: never program this ELF. */
OUTPUT_ARCH(riscv)
ENTRY(main)
MEMORY {
  FLASH (rx) : ORIGIN = 0x00000000, LENGTH = 1M
  RAM (rwx) : ORIGIN = 0x20000000, LENGTH = 20K
}
SECTIONS {
    .text : ALIGN(4) { *(.text .text.*); } > FLASH
    .rodata : ALIGN(4) { *(.rodata .rodata.* .srodata .srodata.*); . = ALIGN(4); } > FLASH
    .data : ALIGN(4) { __global_pointer$ = . + 0x800; *(.data .data.* .sdata .sdata.*); . = ALIGN(4); } > RAM AT> FLASH
    .bss (NOLOAD) : ALIGN(4) { __bss_start = .; *(.bss .bss.* .sbss .sbss.* COMMON); . = ALIGN(4); __bss_end = .; } > RAM
    /DISCARD/ : { *(.eh_frame .eh_frame_hdr .riscv.attributes); }
}
