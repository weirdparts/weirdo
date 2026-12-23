---
title: "USB"
---

Every weirdo CH32X035 image with a USB console enumerates as a CDC serial
port. That port is how you see output, and how weirdo asks the firmware to
enter the ROM loader for the next flash. You can add HID and MIDI functions
beside it without losing either.

## The console

**Rust and Embassy**

```rust
let p = board::init();
let mut console = board::usb_console(p.USBFS, p.PC16, p.PC17);
```

`board::usb_console` consumes the USB controller and pins and returns a
`weird_hal::usb::Console`. The handle provides `try_read`, `try_write`,
`try_flush` and `connected`, plus the standard `embedded_io_async` stream
traits.

**Arduino**

`Serial` is the USB CDC console. The runtime starts USB before C++
constructors and `setup()`. It drops output while no terminal is open, so a
sketch never waits for a host.

The underlying `usb-device` and `usbd-serial` stacks run in the USB
interrupt. Your application does not need to poll USB or spawn a USB task.
1200-baud ROM entry keeps working while your code runs, as long as interrupts
stay enabled.

Chiare appears as `16d0:1600` while your program runs. During an upload,
the chip's built-in loader appears as `1a86:55e0`.

The device takes its identity from the board definition's `[usb]` section.
That covers VID, PID, an optional `product` (the board id by default) and an
optional `manufacturer`. The default manufacturer is "weird.parts".
Both strings are 1 to 31 printable ASCII characters. The USB serial
number comes from the chip's unique ID, the same UID that
`weirdo --device` takes.

Open the console with:

```sh
weirdo monitor
```

## Composite USB: HID and MIDI

List HID reports and MIDI in `[usb]`, in the board definition or per project
with `[env.NAME.board_overrides.usb]` in `weird.toml`:

```toml
[usb]
vid = 0x1209
pid = 0x0001
supply_mv = 3300
hid = ["gamepad"]        # any of keyboard, mouse, consumer, gamepad
midi = true              # one USB-MIDI cable in and out
product = "Pad"          # optional; the board id by default
manufacturer = "Me"      # optional; "weird.parts" by default
```

The CDC console, its endpoints and 1200-baud ROM entry stay the same.

**Rust and Embassy**

Enable the `usb-hid` or `usb-midi` feature. The generated board code refuses
to build without it. `board::usb_console` starts every function. Take the
handles with:

- `weird_hal::usb::Hid::take()`, which gives `try_keyboard`, `try_mouse`,
  `try_consumer`, `try_gamepad`, `keyboard_leds`, and async `send`
- `weird_hal::usb::Midi::take()`, which gives `try_send`, `try_receive`, and
  async `send` and `receive`

**Arduino**

- `Keyboard.h` and `Mouse.h` follow the Arduino library API, US layout only.
- `MIDIUSB.h` follows the MIDIUSB API.
- `weird/UsbHid.h` adds `weird::Gamepad` and `weird::ConsumerControl`.

Each header is a compile error when the board does not configure its report.
Weirdo links HID and MIDI whenever the board lists them, because they are in
the descriptors the device enumerates. Their C ABI functions,
`weird_usb_hid_*` and `weird_usb_midi_*` (ABI version 8), add code only when
called.

Reports wait up to about 10 ms for the host, and return at once while no host
has configured the device. macOS may open its keyboard setup assistant for a
new keyboard report.

### What the host sees

- With neither `hid` nor `midi`, the device is the original CDC-only device.
  A host test compares its descriptors with the hardware-qualified chain.
- Otherwise it becomes an IAD composite (class EF/02/01). bcdDevice 0x01xx
  encodes the function set, so hosts that cache drivers per VID, PID and
  bcdDevice see a different device for each set.
- One HID interface carries every selected report on one 1 ms interrupt IN
  endpoint, with Arduino's report IDs: mouse 1, keyboard 2, consumer 3,
  gamepad 4.
- HID uses the report protocol only, so there is no BIOS boot keyboard.
  Keyboard LEDs arrive by SET_REPORT.
- MIDI takes interfaces 0 and 1, because `usbd-midi`'s AudioControl header
  names interface 1.
- Composite builds add endpoints EP5 to EP7 and use a 256-byte control buffer.

## Flash cost

Measured with toolchain 2026.11.02. Console-only images compile none of the
composite code. Their USB start-up is the qualified CDC chain, and their size
matches the build before composite support, within 8 bytes.

| Image | Bytes |
| --- | --- |
| Rust `board-io` (CDC only) | 25904 |
| G8U6 example `usb-echo` (CDC only) | 18604 |
| Rust `usb-hid` (CDC and gamepad) | 28804 |
| Arduino default sketch | 24876 |
| Arduino gamepad, keyboard, mouse, consumer, MIDI and `UsbPd` | 40248 |
| G8U6 Arduino gamepad sketch | 22388 |

## Status

The CDC console is hardware-tested on both parts: echo for Rust, Embassy and
Arduino, port reopen and 1200-baud entry. On LQFP48, the `usb-hid`
gamepad enumerated on macOS as a composite (class 239, bcdDevice 1.08) with
the console still reporting. Plain `weirdo flash` entered the ROM through
it. Keyboard, mouse, consumer and MIDI reports are host-tested and build-only.
See [status](https://github.com/weirdparts/weirdo/blob/main/docs/reference/chips/ch32x035/status.md).
