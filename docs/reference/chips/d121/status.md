# D121 status

Hardware results cover one D121BAV test setup. These results describe
the chip drivers. Verify the peripherals, memory and recovery paths on your
[custom board](../../../src/content/docs/hal/board-files.md#d121-wiring). D121BBV has build and
image-validation coverage only.

## Components

| Component | Implementation and evidence |
| --- | --- |
| Peripheral ownership | Single acquisition. UART and pin tokens cannot be cloned |
| Runtime | E907 SRAM entry, BSS, stack, CLIC vectors and critical sections. Boots on BAV |
| GPIO | PE12 backlight, the onboard touch input and its interrupts exercised. External header electrical behavior not measured |
| UART | Blocking and interrupt-driven async I/O, 8N1. Async receive, transmit, echo and rearming tested |
| Time | Coherent 64-bit reads, alarm races and the Embassy queue. Recurring ticks observed |
| Firmware | Embassy heartbeat and console, display demo and interactive touch demo tested |
| Image and loader | Vendor-compatible AIC header. SRAM write, read-back and execute verified |
| PSRAM | Uncached OPI memory at a nominal 96 MHz. Full 4 MiB and two framebuffers passed |
| Display | RGB565 scanout with repeatable CRCs, confirmed color bars and animation. Async cancellation with concurrent UART and timer tasks passed |
| QSPI and NOR | Command transport and `embedded-storage` NOR driver. JEDEC and SFDP, full backup and program with readback passed |
| Persistent boot | Display and touch work after RESET. The software BOOT path reaches ROM stage 0. SD agent recovery passed |
| I2C and touch | Blocking I2C1 on PA2/PA3 with the GT911 passed identity, coordinate, drag and release checks. Arduino and MicroPython transfers passed at 100 and 400 kHz. I2C0 and other routes untested |
| SPI1, ADC and PWM | Drivers and Arduino/MicroPython bindings implemented. ADC conversions and PWM configuration checked. SPI transfers, ADC accuracy and PWM waveforms unqualified |
| QSPI full duplex `SpiDevice` | Implemented. Needs hardware validation |
| GPIO interrupts | Callbacks from PSRAM and deferred MicroPython delivery passed against the onboard touch interrupt. Other routes unqualified |
| Watchdog and reset | Feed, expiry and reset tested through the Arduino and MicroPython bindings |
| Async I2C, general DMA, USB, audio | Not implemented |

The 396 MHz CPU configuration passed the SRAM panel test, including PSRAM
initialization, concurrent Embassy timers, CRC checks and presentation
cancellation. That shows the chip works at that setting. It is not an
independent measurement of the frequency.

## Checks that need more equipment

| Check | What it needs |
| --- | --- |
| SPI1 electrical operation | Verified accessible pins, jumper wiring and a known SPI device or loopback. A logic analyzer helps |
| ADC accuracy | Known reference voltages and measurement equipment |
| PWM waveform accuracy | An oscilloscope or logic analyzer on an accessible output |
| Power loss during flash program or erase | Controlled power switching and a verified independent recovery method |

Qualifying another PCB's pinout, memory, clocks and recovery needs a second
physical board. See the [roadmap](../../roadmap.md) for the full list of
remaining work.

## Records

Implementation notes:
[D121 implementation and bring-up](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/d121.md),
[PSRAM controller sequencing](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/psram.md),
[runtime entry](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/runtime-entry.md),
[hardware diagnostics](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/firmware/d121/README.md).

[Validation records](https://github.com/weirdparts/weirdo/tree/main/docs/internal/development/validation)
include the original wiring, logs and image hashes.

| Area | Records |
| --- | --- |
| Runtimes | [runtime expansion](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/validation/runtime-expansion-2026-10-31.md), [watchdog clock](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/validation/watchdog-clock-2026-11-01.md), [RTC investigation](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/validation/d121-rtc-2026-11-01.md) |
| Other boards | [board portability](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/validation/board-portability-2026-10-31.md), [custom boards](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/validation/custom-boards-2026-10-27.md) |
