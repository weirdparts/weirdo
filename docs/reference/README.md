# Technical reference

For your first project, [choose your board](https://docs.weirdware.net/). This reference covers APIs, chip details and hardware validation.

## Rust HAL

- [Find a peripheral by task](https://docs.weirdware.net/hal/)
- [Chiare in Rust](../src/content/docs/hal/chiare.md) and [two tasks with Embassy](../src/content/docs/hal/embassy.md)
- [Diretta in Rust](../src/content/docs/hal/diretta.md)
- [Custom D121 projects](../src/content/docs/hal/d121.md) and [serial buses](../src/content/docs/hal/d121-buses.md)
- [Custom board files](../src/content/docs/hal/board-files.md)
- [API lookup](../src/content/docs/hal/api.md)

## AG32 and FPGA projects

- [Circuits and peripherals](../src/content/docs/hal/ag32.md)
- [Processor peripherals](../src/content/docs/hal/processor.md)
- [Interrupts and DMA](../src/content/docs/hal/interrupts.md)
- [Clocks and timing](../src/content/docs/hal/timing.md)
- [Block RAM](../src/content/docs/hal/memory.md)
- [Verilog and signal capture](../src/content/docs/hal/verilog.md)
- [Diretta wiring, flash boot and measurements](boards/diretta.md)

## Commands and tools

- [Command reference](weirdo/cli.md)
- [Managed toolchains](weirdo/toolchains.md)

## CH32X035

- [Analog](../src/content/docs/chips/ch32x035/analog.md)
- [Flash budget](../src/content/docs/chips/ch32x035/flash-budget.md)
- [Option bytes](../src/content/docs/chips/ch32x035/option-bytes.md)
- [Pins and buses](../src/content/docs/chips/ch32x035/pins-and-buses.md)
- [PIOC Rust reference](../src/content/docs/chips/ch32x035/pioc-language.md)
- [Writing PIOC programs](../src/content/docs/chips/ch32x035/pioc-programs.md)
- [PIOC](../src/content/docs/chips/ch32x035/pioc.md)
- [Power and clocks](../src/content/docs/chips/ch32x035/power-and-clocks.md)
- [CH32X035 test coverage](chips/ch32x035/status.md)
- [Storage and watchdog](../src/content/docs/chips/ch32x035/storage-and-watchdog.md)
- [Timers and PWM](../src/content/docs/chips/ch32x035/timers-and-pwm.md)
- [Flashing and recovery](chips/ch32x035/usb-and-recovery.md)
- [USB-PD](../src/content/docs/chips/ch32x035/usb-pd.md)
- [USB](../src/content/docs/chips/ch32x035/usb.md)
- [CH32X035](../src/content/docs/chips/ch32x035.md)

## D121

- [Display](../src/content/docs/chips/d121/display.md)
- [Flash and recovery](chips/d121/flash-and-recovery.md)
- [PSRAM](../src/content/docs/chips/d121/psram.md)
- [D121 status](chips/d121/status.md)
- [ArtInChip D121](../src/content/docs/chips/d121.md)

## Writing applications

- [Arduino libraries](arduino/libraries.md)
- [Arduino](arduino.md)
- [Host examples](host-examples.md)
- [MicroPython libraries](micropython/libraries.md)
- [MicroPython](micropython.md)
- [Choose a runtime](runtimes.md)
- [Graphics](../src/content/docs/rust/graphics.md)
- [I2C and touch](../src/content/docs/rust/i2c-touch.md)
- [Rust and Embassy](../src/content/docs/rust.md)

## Development

- [Roadmap](roadmap.md)
- [Support matrix](support.md)
