---
title: "Flash budget"
---

Flash is the main limit on the CH32X035. It has 62 KiB (63488 bytes) for
everything.
This page lists what common images cost and how weirdo keeps Arduino sketches
small.

## Layouts

| Project | Application | Data partition |
| --- | --- | --- |
| Chiare | 60 KiB (61440 bytes) | 2 KiB |
| Custom QFN28 | 28 KiB (28672 bytes) | None by default |
| Custom LQFP48, Rust or Embassy | 28 KiB | None by default |
| Custom LQFP48, Arduino | 40 KiB (40960 bytes) | None by default |

The scaffold leaves room for existing data. Check the board's layout before
increasing `size` under `[env.prototype.flash.application]`. A
[data partition](/chips/ch32x035/storage-and-watchdog/) also needs space
outside the application.

SRAM is 20 KiB, or 16 KiB with a [`[pioc]`](/chips/ch32x035/pioc/) section,
which reserves the top 4 KiB.

## What fits

Sizes are flash bytes with managed toolchain 2026.11.02. They vary by up to a
few hundred bytes with the build paths.

| Image | Bytes |
| --- | --- |
| LQFP48 Arduino default sketch | 24884 |
| LQFP48 Arduino default sketch plus LittleFS | 45216 |
| LQFP48 Arduino, every binding | 41604 |
| LQFP48 Arduino, every binding plus LittleFS | 61232 |
| LQFP48 Arduino HID, MIDI and `UsbPd` sketch | 40248 |
| QFN28 Arduino default sketch | 22952 |
| QFN28 Arduino, every binding plus LittleFS | 50868 |
| Rust `board-io` (Embassy, USB console) | 25904 |
| Rust `usb-hid` (console and gamepad) | 28804 |
| Rust `usb-pd`, compact PD sink | 32160 |
| Rust `usb-pd-engine`, `usbpd` crate | 61192 |
| G8U6 example `usb-echo` | 18604 |

The largest LQFP48 sketch in the table needs 61232 bytes. Even a 60 KiB
application partition would leave only 208 bytes free.

On a custom QFN28 board, the default sketch needs 23 KB of the 28 KiB scaffold partition.
Each binding adds 1 to 3 KB when used, and LittleFS adds about 20 KB. Raise
`flash.application.size` before you add much. A sketch using the op-amp,
comparator and touch classes was about 30.8 KB on both parts.

Arduino static RAM is about 4.5 KiB, plus a 4 KiB stack, plus a 4 KiB heap
when the sketch allocates.

## How Arduino sketches stay small

Weirdo builds the Arduino runtime with only the C ABI groups your sketch
calls, so an unused binding costs nothing.

After arduino-cli compiles the core, libraries and sketch into one archive,
weirdo links that archive alone with `--gc-sections` from `weird_foreign_main`
and the constructor tables. It then reads which `weird_*` functions the
remaining code still calls and builds the runtime with the matching groups:

| Group | Selected by |
| --- | --- |
| `analog` | `weird_adc_*`, `weird_pwm_*` |
| `irq` | `weird_gpio_irq`, `weird_interrupts_set` |
| `storage` | `weird_storage_*` |
| `analog-front` | `weird_opamp_*`, `weird_comparator_*`, `weird_touchkey_*` |
| `pioc` | `weird_pioc_*` |
| `pd-sink` | `weird_usbpd_*` |
| `usb-hid`, `usb-midi` | `weird_usb_hid_*`, `weird_usb_midi_*`, or the board's `[usb]` listing HID reports or MIDI |
| `i2c`, `i2c-target`, `spi` (LQFP48 only) | `weird_i2c_*`, `weird_i2c_target_*`, `weird_spi_*` |

The build prints the result, for example `Arduino C ABI groups: irq`. Every
sketch selects `irq`, because the runner calls `interrupts()` before
`setup()`.

Sometimes the final image still contains a function from a left-out group,
reachable only from a runtime-side root such as an interrupt handler the
sketch defines. Weirdo then rebuilds with that group. A function the sketch
calls never ends up as its `WEIRD_NOT_SUPPORTED` stub. QFN28 calls to `weird_i2c_*` and
`weird_spi_*` keep their documented stubs.

I2C target mode is its own group, so `Wire` as a controller does not link the
target driver or the I2C interrupt handlers.

:::note
`Wire.begin(address)` on a `TwoWire` is inlined into the calling file. That
file then defines the helper the target support hangs off, and `Wire.cpp`'s
vtable slot refers to the helper weakly. So `begin(address)` reached only through an
`arduino::HardwareI2C` pointer, in a program that never calls it on a
`TwoWire`, returns `WEIRD_NOT_SUPPORTED`.
:::

The analog-front support adds about 0.5 KB to every CH32 Arduino image, used
or not.

## Making a Rust image smaller

- Keep `opt-level = "s"`. The examples are already smallest there, and at
  `"z"` they grow.
- Use `panic-halt` instead of `panic-handler` to save about 2 KiB. You lose
  panic crash reports, but the trap handler stays.
- Use the compact USB-PD sink (`pd-sink`, about 5 KB) instead of the `usbpd`
  crate (about 36 KB). That saves the most.

## Status

The size history, the measurements behind the choices above, and the options
measured but not applied are on the
[status page](https://github.com/weirdparts/weirdo/blob/main/docs/reference/chips/ch32x035/status.md#flash-size-work).
