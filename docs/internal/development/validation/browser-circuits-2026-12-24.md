# Circuits and clocks from the browser, 2026-12-24

One AG32VF303KCU6 on macOS. `app/test/browser.test.mjs` built these programs in Chrome.
A script uploaded them with the USB loader's protocol and read the port.

| Program | Settings | Result |
| --- | --- | --- |
| Rust, `app/test/peripherals` | 60 MHz, `uart1`, `spi0`, `i2c0`, `can0`, `gptimer0`, `gpio2`, `extint` | Same output as the CLI's build: 100 UART bytes in 7.2 ms (CLI 7.1), an SPI transfer in 56 us (51), no I2C device, 50 timer interrupts in 48 ms, CAN at 500 kbit/s, CRC-32 `cbf43926` |
| MicroPython with a Verilog counter | 50 MHz, `mem32` | About 506,500 ticks in `sleep_ms(10)` |
| Arduino with the same counter | 50 MHz, `uart1`, two `lights` pins | About 500,300 ticks in `delay(10)`, `F_CPU` 50,000,000 |
| Rust | `pll_input = "oscillator"` | `OscillatorTrim` settled at 68, as in the earlier CLI test |
| Rust, CLI build | `external_clock`, `weirdo run` over USB | The circuit loaded and the processor ran from the PLL |

Nothing was connected to the pins. Not checked: data on the UART, SPI, I2C and CAN pins, a signal on
the external clock's pin, `mac0`, which only built, and a browser's own upload of these programs.
