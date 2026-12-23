# Guition JC4827Q343

Board support for the ArtInChip D121BAV version of the Guition JC4827Q343. The
board has a 480 x 272 RGB display with GT911 multitouch, 4 MiB of in-package
PSRAM and 16 MiB of SPI NOR flash. This crate,
`weird-board-guition-jc4827q343`, selects `d121bav` and generates its wiring
helpers from
[the shared board definition](../../board-definitions/guition-jc4827q343.toml).

Rust, Embassy, Arduino and MicroPython all run on this board. Arduino and
MicroPython are experimental.

## Run something

Create a project with `weirdo init my-app --board guition-jc4827q343`, or try
the bundled multitouch demo:

```sh
weirdo --board guition-jc4827q343 run --example interactive
weirdo --board guition-jc4827q343 monitor
```

Before `run`, remove any recovery SD card. Then enter the ROM loader: hold
BOOT, tap RESET, keep BOOT held for two seconds, then release it. The USB
serial bridge cannot do this for you. The CLI leaves DTR/RTS alone and
disables hang-up-on-close on macOS and Linux, because toggling those lines can
reset running firmware.

`run` executes from SRAM and leaves flash unchanged. RESET boots the image
stored in flash. Persistent applications must keep the software BOOT recovery
hook. The hook samples BOOT on PA0 before that pin becomes UART0 TX. See
[flash and recovery](../../docs/reference/chips/d121/flash-and-recovery.md).

Arduino and MicroPython support both RAM and persistent projects. Their RAM
applications execute from PSRAM through an SRAM loader.

## Use the board crate

```toml
[dependencies.weird-hal]
path = "../weird-hal"
default-features = false

[dependencies.board]
package = "weird-board-guition-jc4827q343"
path = "../weird-hal/boards/guition-jc4827q343"
features = ["embassy-time-driver", "embedded-graphics"]
```

The crate's features are `embassy-time-driver`, `embassy`, `async`, `rt`,
`embedded-graphics` and `nor`. Each forwards to the `weird-hal` feature of the
same name. Use Embassy's main attribute with the HAL entry adapter:

```rust,ignore
#[embassy_executor::main(entry = "weird_hal::entry")]
async fn main(spawner: embassy_executor::Spawner) {
    let peripherals = board::init().unwrap();
    // Initialize devices and run application tasks.
}
```

Import drivers and traits directly from `weird_hal`. `console()` supplies
UART0. `display::take` reserves the RGB pads and returns a backlight output
that starts off. `display::TIMING` and `display::CLOCK_PHASE` configure
scanout. `touch::take` configures the I2C bus and runs the touch reset and
address sequence. The `try_` helpers return the resources if initialization
fails.

See [display](../../docs/src/content/docs/chips/d121/display.md),
[I2C and touch](../../docs/src/content/docs/rust/i2c-touch.md) and the
[multitouch demo](../../docs/internal/development/interactive-demo.md).
For different wiring, use a
[custom board definition](../../docs/src/content/docs/boards/custom-boards.mdx).

## Hardware

| Peripheral | Configuration |
| --- | --- |
| CPU | ArtInChip D121BAV |
| PSRAM | 4 MiB in-package memory |
| Display | 480 x 272, high RGB565 route on PD0..PD15 and PD24..PD27 |
| Pixel clock | Nominal 9 MHz, 270-degree phase |
| Backlight | PE12, active high |
| Touch | GT911, I2C1 address `0x5d` |
| Touch pins | PA2 SCL, PA3 SDA, PD23 reset, PD22 INT |
| Console | UART0, PA0 TX / PA1 RX, 115200 baud |
| NOR | 16 MiB Puya profile, JEDEC `85 20 18`, QSPI0 PB0..PB5 |
| USB-C | WCH serial bridge, USB ID `1a86:7523` |
| BOOT | Software boot button on PA0, active low |

Nobody has verified the PCB revision, external-header assignments, panel
controller identity or oscillator marking. Check the chip marking and board
wiring before you use this profile with another revision.

## Status

GPIO, the console UART, timing, PSRAM, the RGB display, I2C1 touch and NOR have
run on this board. Arduino and MicroPython also pass onboard I2C, ADC
conversion and GPIO interrupt tests. The I2C and interrupt tests use the touch
controller. PWM configuration has been checked. SPI1 transfers and the QSPI
full-duplex interface still need hardware validation. ADC accuracy and PWM
waveforms remain unqualified. The D121 backend does not implement shared SPI
buses, async I2C, general DMA, USB or audio.

See the [support matrix](../../docs/reference/support.md) and
[roadmap](../../docs/reference/roadmap.md).
