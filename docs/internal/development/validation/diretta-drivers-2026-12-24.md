# Arduino and MicroPython drivers on Diretta, 2026-12-24

One AG32VF303KCU6 on macOS, programmed over USB. Nothing was connected to the
pins. For the data tests, a temporary build of the CLI joined the receive line to
the transmit line inside the `uart1`, `can0` and `spi` cores. All other parts were
the ones that ship.

| Check | Arduino, 50 MHz | MicroPython, 50 MHz |
| --- | --- | --- |
| `uart1` at 115200 | 100 of 100 bytes | 100 of 100 bytes |
| `can0` at 500 kbit/s | An 11-bit frame | An 11-bit and a 29-bit frame |
| `spi` | 256 bytes in each mode and bit order at 1, 4 and 25 MHz | 256 bytes in each mode, both bit orders; 1,000 bytes at 5 MHz in 3.2 ms |
| `i2c0` with pad pull-ups | Address refused, as expected | `scan()` found nothing |
| `pwm`, `gptimer0`, `gptimer4` | Accepted; timer registers give the rate and duty | Registers give 20 kHz and 25% |
| `adc0` | Read a pin that the SPI core held high as full scale | Not run |
| Pin interrupts, `gpio` core | 50 rising and 100 changing edges, 20 us apart | 20 rising, 20 falling and 40 changing edges |
| `gpio1` | Output reads back, input reads its pull-up, wrong direction refused | Not run |

Without `usb` and `lights`, at 124 MHz, Arduino, MicroPython and Embassy each ran
for 4 s by their own clock and then asked for the uploader. It appeared after
4.30 to 4.36 s. The first two did so only after a correct UART loop.

Embassy with USB kept a one-second ticker within 0.1% of the computer's clock at
25, 50 and 150 MHz. Those rates were refused before: the driver's 4 MHz tick
needed a clock that is a multiple of 4 MHz.

`external_clock` beside `usb0` started from flash and from RAM with the released
2026.12.10-r2 engine. The PLL ran, the circuit loaded and USB serial worked. No
clock was connected to U0_RX.

The packed circuit of the default MicroPython project is 2,974 bytes, down from
10,090. The project's own files can use about 16 KiB of the first slot, up from 10.

Not checked: an external device on any bus, analog accuracy, PWM on a pin with an
instrument, and `spi` with a device's own timing. `app/test/browser.test.mjs`
builds both languages with these cores in Chrome.
