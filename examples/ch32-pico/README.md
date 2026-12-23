# ch32-pico examples

Example applications for the [ch32-pico](../../boards/ch32-pico/README.md)
catalog board (CH32X035C8T6). They select `board = "ch32-pico"` directly, so
wiring comes from [the shared definition](../../board-definitions/ch32-pico.toml).
Each example is an environment in this directory's `weird.toml`.

## Run an example

From this directory:

```sh
weirdo sync
weirdo --env i2c-scan build
weirdo ports
# Weirdo firmware enters the loader by itself. Otherwise hold BOOT while
# plugging in USB, or start this and plug in a blank board.
weirdo --env i2c-scan flash
weirdo --port /dev/cu.usbmodemSERIAL monitor
```

## Examples

| Environment | Source | Behavior |
| --- | --- | --- |
| `board-io` | [board_io.rs](src/bin/board_io.rs) | Blinks the status LED; reports VDD and VBUS (PB0, VBUS / 11) once a second |
| `i2c-scan` | [i2c_scan.rs](src/bin/i2c_scan.rs) | Probes 0x08 to 0x77 on the header I2C bus (PA10/PA11) every two seconds |
| `spi-loopback` | [spi_loopback.rs](src/bin/spi_loopback.rs) | With pin 25 (PA7) jumpered to pin 21 (PA6), checks async DMA SPI1 at 1, 6 and 12 MHz |
| `motor-pwm` | [motor_pwm.rs](src/bin/motor_pwm.rs) | Three-phase sine PWM on TIM1: high side PB9 to PB11, low side PB6 to PB8, 20 kHz centre-aligned with 1 µs dead time; PB5 is an active-low fault (break) input. `r` restarts after a break |
| `analog` | [analog.rs](src/bin/analog.rs) | OPA1 x4 PGA of the VBUS divider onto PA3, and a touch key on pin 31 (PA0) that lights the LED; build-only |
| `usb-pd` | [usb_pd.rs](src/bin/usb_pd.rs) | USB-PD sink bounded by `board::USB_PD_MAX_MV`, with a 2 s watchdog; reports the contract, source PDOs and measured VBUS |
| `usb-pd-engine` | [usb_pd_engine.rs](src/bin/usb_pd_engine.rs) | The same policy on the `usbpd` crate's async engine |
| `usb-hid` | [usb_hid.rs](src/bin/usb_hid.rs) | CDC console plus a HID gamepad whose button 1, hat and X axis change every 500 ms |
| `pioc-neopixel` | [pioc_neopixel.rs](src/bin/pioc_neopixel.rs) | Rainbow on 16 WS2812 LEDs from the PIOC on PC7 (header pin 35 after bridging SJ1); build-only |
| `pioc-custom` | [pioc_custom.rs](src/bin/pioc_custom.rs) | An inline `pioc!` square wave on PC7 retuned over the async mailbox; build-only |
| `pioc-rust` | [pioc_rust.rs](src/bin/pioc_rust.rs) | A square wave on PC7 written in Rust with `#[pioc::program]`, retuned through a shared variable |

The `pioc-*` environments use [boards/ch32-pico-pioc.toml](boards/ch32-pico-pioc.toml),
which adds `[pioc]` to the catalog board. See the
[CH32X035 guide](../../docs/src/content/docs/chips/ch32x035.md).

Each starts USB before other work, so 1200-baud ROM entry stays available.
`usb-pd` uses weird-hal's compact interrupt-driven sink, and `usb-hid` adds
`hid = ["gamepad"]` through `board_overrides` in `weird.toml`. Both use a
32 KiB application. `usb-pd-engine` uses the `usbpd`
policy engine and needs the chip's whole 62 KiB. The others use a 28 KiB
application.

The catalog board limits USB-PD to 5 V because header pin 40 carries VBUS
unswitched. Read the
[CH32X035 USB-PD guide](../../docs/src/content/docs/chips/ch32x035/usb-pd.md) before
raising the limit in a local board definition.

The welcome firmware that new boards ship with is in
[factory/ch32-pico](../../factory/ch32-pico/README.md).

## Status

`board-io`, `i2c-scan` (no target attached), `usb-pd` and
`usb-pd-engine` (5 V source) and `usb-hid` have run on a rev A board.
`pioc-rust` has run on a rev A board with SJ1 open. `spi-loopback`,
`motor-pwm`, `analog`, the other `pioc-*` examples and an I2C scan with a
device have not.
