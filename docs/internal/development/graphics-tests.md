# Graphics validation

`scripts/check.sh` runs layout and overflow tests, checks native RGB565 values
and extreme clipping coordinates, and cross-builds the adapter and shared scene
for `riscv32imac-unknown-none-elf`. The host simulator compares the full scene
pixel for pixel against its own renderer. A second comparison exercises 8,316
solid/contiguous fill cases with offscreen rectangles, short color iterators,
zero-sized areas, and padded rows. Padding and surplus storage use sentinel
values to detect unintended writes.

The default simulator build is headless and exports PNG without SDL. Optional
window support is confined to the host workspace. These tests do not validate
PSRAM, DMA, cache maintenance, panel timings, or physical display output.
