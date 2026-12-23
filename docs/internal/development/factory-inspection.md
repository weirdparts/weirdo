# Read-only factory flash inspection

The Q343 factory shell stops answering before the application enables display
timing. The SRAM flash inspector reads the factory binary to recover its panel
settings without modifying flash.

This is a private diagnostic in `docs/internal/development/firmware/d121/src/bin/flash_read.rs`, not a general
SPI HAL. It claims the factory's PB0..PB5 route. PB0 is WP#, PB3 is HOLD#, PB1 is
MISO, PB2 is CS0, PB4 is clock, and PB5 is MOSI. WP# and HOLD# stay high; the
remaining pins use SPI0. Panel and backlight pins remain untouched.

The inspector requires ROM entry into SRAM, no XIP execution or other QSPI users,
and the supplied startup that stops inherited ROM DMA. It preserves the ROM's
384 MHz PLL_FRA0 and divides a 96 MHz module clock to 3 MHz SPI. Transfers use
polled FIFOs and bounded waits, with DMA disabled.

Only two flash opcodes exist: `0x9f` for JEDEC ID and `0x03` for single-lane reads
with 24-bit addresses. The observed `85 20 18` ID is required. There is no
write-enable, status write, program, erase, or arbitrary-opcode operation. The
serial interface accepts identity queries and reads of 1..1024 bytes inside the
16 MiB device. A hardware transfer failure faults the reader until reset.

```sh
(cd docs/internal/development/firmware/d121 && weirdo --env flash-inspect build)
# Enter ROM download mode with BOOT + RESET first.
python3 docs/internal/development/tools/d121_flash_read.py /dev/cu.usbserial-110 \
  reference-downloads/guition/factory/boot.bin \
  --image docs/internal/development/firmware/d121/target/weirdo/flash-inspect/riscv32imac-unknown-none-elf/release/d121bav-flash-inspect.aic \
  --offset 0 --length 0x10000
```

The loader validates and verifies the uploaded SRAM image. Once it is running,
omit `--image` to read another range without resetting or reuploading. Normal
reset restores factory boot.

Requests and responses carry CRC32. Each block is read twice and must match.
The host refuses existing output files, writes a `.partial` during capture,
then publishes the completed binary and a JSON record with offset, length,
JEDEC ID, SHA-256, and verification method. Captures stay under ignored
`reference-downloads/`; do not commit the factory binary.

The first 64 KiB capture passed on this Q343. Its boot configuration places a
256 KiB `spl` partition before a 2 MiB `os` partition. The FIT header at flash
`0x40000` identifies a 985,080-byte RISC-V segment at flash `0x40800`, loaded and
entered at `0x40000000`. These describe this image, not other boards.

Register sources are the D12x user manual and Luban-Lite `77fbe30d` files
`hal/qspi/hal_qspi.c`, `hal/qspi/qspi_hw_v1.1.h`, and
`hal/cmu/aic_hal_clk_def_v12.c`. See the
[factory observations](validation/jc4827q343-factory-2026-10-27.md).
