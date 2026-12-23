# Left Shift Logical ch32-pico

A CH32X035C8T6 (LQFP48) board on the Raspberry Pi Pico footprint, with USB-C,
native USB-PD and 37 GPIOs. The rev A hardware source is
[fcjr/ch32-pico](https://github.com/fcjr/ch32-pico). The board
definition is [`board-definitions/ch32-pico.toml`](../../board-definitions/ch32-pico.toml).

Left Shift Logical designed it independently. It is not a weird.parts product,
but it is a catalog board like any other. Its USB manufacturer string is "Left
Shift Logical".

Support is experimental. MicroPython is unavailable on this chip. The
[status](#status) section at the end lists what has run on hardware.

## First plug-in

New boards come with a welcome program. Plug the board into USB. The red LED
flashes three times, then blinks once a second. Create a project and open its
terminal to see a greeting with the board's unique ID, firmware version,
supply readings and a health line:

```sh
weirdo init app --board ch32-pico
cd app
weirdo sync
weirdo monitor      # Ctrl-] to quit; any serial terminal at 115200 baud also works
```

Type `h` to repeat the greeting, or `?` for the one-line self-test the factory
station reads. Then quit the terminal and install your program:

```sh
weirdo flash
```

`weirdo flash` finds the running program and switches the board into its ROM
loader for you. Your program replaces the welcome program. The board keeps the
same USB console, so the next `weirdo flash` works the same way.

If the board shows no serial port, it may be blank (for example after
`weirdo erase --yes`). A blank board shows only the ROM loader, for about 10
seconds after each plug-in. Start `weirdo flash` first (it waits up to 60
seconds), then plug the board in. For firmware that is not weirdo's or does
not start, hold BOOT while plugging in USB, then release it.

## Build and flash a program

```sh
weirdo init app --board ch32-pico --runtime embassy   # or rust, arduino
cd app
weirdo sync
weirdo build
# Boards with the welcome or any Weirdo firmware enter the loader by themselves.
# Otherwise: start this, then plug in USB (holding BOOT if firmware is present).
weirdo flash
# Later: request ROM entry through the running application.
weirdo --port /dev/cu.usbmodemSERIAL flash --initiate
```

There is no board package crate. CH32 projects generate their helpers from the
board definition at build time (`board::usb_console`, `board::i2c1`,
`board::pin!(p, status_led)`, `board::storage`, `board::USB_PD_MAX_MV`).
Rust, Embassy and Arduino all take their wiring from that one file. Catalog
projects
use the whole 62 KiB of flash: a 60 KiB application and a 2 KiB data
partition. The [examples](../../examples/ch32-pico/README.md) cover the LED,
VBUS sense, I2C, SPI and USB-PD.

## Hardware

| Function | Wiring |
| --- | --- |
| MCU | CH32X035C8T6, 48 MHz HSI, 62 KiB flash, 20 KiB SRAM, 3.3 V supply |
| Console | USB CDC on PC16/PC17; 1200-baud ROM entry (`usb-cdc-1200`) |
| ROM loader | A blank chip offers it for about 10 s after power-up. BOOT (SW2) pulls D+ up through 4.7 kΩ; hold it while plugging in USB. With weirdo firmware, BOOT held through RESET also works |
| Recovery | SDIO/SDCK pads (PC18/PC19) for WCH-Link; `recovery = "swd"` |
| RESET | PA21, header pin 30 and SW1; RST once provisioned (new chips ship with PA21 as a GPIO) |
| Status LED | PB3, active high (`status_led`) |
| VBUS sense | PB0, ADC channel 8, VBUS / 11 (`vbus_sense`) |
| USB-PD | CC1 PC14, CC2 PC15, 5.1 kΩ Rd; `[usb_pd] max_mv = 5000` |
| I2C1 | Header pins 7 (PA10 SCL) and 6 (PA11 SDA); `[buses.i2c1]`, 100 kHz |
| SPI1 | Header pins 24 (PA5 SCK), 25 (PA7 MOSI), 21 (PA6 MISO); CS is any GPIO, e.g. pin 22 (PA4) |
| USART1 | Header pins 1 (PB10 TX) and 2 (PB11 RX) |
| USART2 remap 2 | Header pins 12 (PA15 TX) and 14 (PA16 RX) |
| USART4 remap 1 | PA5 TX / PA9 RX (header pins 24 and 5) |
| ADC | Header PA0, PA1, PA2 (pins 31, 32, 34), PA4 to PA7; back pads PA3, PB1 |

Arduino pin numbers are pad IDs, `port * 32 + pin`. PA10 is 10 and PB3 is 35.
Header pin 35 reaches PC7 only after bridging solder jumper SJ1.

## VBUS and USB-PD

Header pin 40 is USB VBUS with no switch, current limit or reverse blocking. It
is 5 V until firmware negotiates a higher USB-PD contract. The catalog board
sets `usb_pd.max_mv = 5000`, so the [usb-pd example](../../examples/ch32-pico/src/bin/usb_pd.rs)
and any policy that honours `board::USB_PD_MAX_MV` stay at 5 V. To allow more,
copy the definition with `weirdo init app --custom --from ch32-pico`. Raise
`max_mv` only after checking everything connected to pin 40. Start a watchdog
in PD firmware, because a hung MCU leaves the last negotiated voltage on
pin 40.

## Limits

- The smallest MicroPython REPL build does not fit in 62 KiB with the USB
  console.
- Op-amps and comparators have passed only a no-wiring self-test. Touch keys
  are hardware-tested on pin 31. See the
  [CH32X035 guide](../../docs/src/content/docs/chips/ch32x035.md).
- Builds using the `usbpd` engine keep time on TIM2, so TIM2 PWM is
  unavailable in them. The compact `pd-sink` uses SysTick and leaves TIM2 free.
- PA21 stays the RST input on the catalog board. A local copy can make it a
  GPIO with `[option_bytes] reset_pin = "gpio"` and `weirdo option-bytes`
  (reads are hardware-tested; writes are not yet). RESET then stops working.
- The board uses the `1209:0001` test USB identity. Shipping boards need an
  allocated product ID. See
  [before shipping](../../docs/internal/development/factory/provisioning.md#before-shipping)
  in our factory notes.
- Electrical qualification (current rating, PD compliance and thermal
  behaviour) is still open in the hardware repository.

## Status

On one rev A board these have run: USB flashing, the CDC console for all three
runtimes, 1200-baud and BOOT ROM entry, ADC, flash storage and LittleFS, the
watchdog, crash recovery, a 5 V USB-PD contract, a composite HID gamepad, touch
keys, the PIOC self-test and factory provisioning. I2C, SPI, the remapped
UARTs, interrupts on PA16 to PA23 and the timers passed self-tests that need no
wiring. Tests with jumpers, a real I2C target and a scope are still open.

See the [CH32X035 status](../../docs/reference/chips/ch32x035/status.md)
and the
[validation record](../../docs/internal/development/validation/ch32-pico-2026-11-11.md).
