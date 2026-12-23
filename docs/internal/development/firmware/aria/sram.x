ENTRY(_start)
MEMORY {
    SRAM (rx) : ORIGIN = 0x20000000, LENGTH = 12K
}
SECTIONS {
    .text : { *(.text .text.*) } > SRAM
    /DISCARD/ : { *(.comment) }
}
ASSERT(_start == ORIGIN(SRAM), "entry outside start of SRAM")
