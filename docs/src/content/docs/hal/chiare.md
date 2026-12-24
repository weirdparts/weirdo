---
title: Chiare in Rust
description: Drive the onboard LED, keep the USB console running and read an analog input with the CH32X035 HAL.
---

On Chiare the processor controls the LED directly. Start by switching
the light on and off. Then use it to show whether an analog input is
above or below half scale.

## Create a Rust project

[Install Weirdo](/start/install/) and start in a new folder. The Arduino
project from the [first guide](/boards/chiare/) can stay where it is.

```sh
weirdo init chiare-rust --board chiare --runtime rust
cd chiare-rust
```

The preset names D1 `status_led` and connects it to PB12.
You can see the wiring in `boards/chiare.toml`.

## Drive an output

Replace `src/main.rs` with this program.

```rust
#![no_std]
#![no_main]

use weird_hal::chip::{delay::Delay, gpio::{Level, Output}};

pub mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}

#[weird_hal::entry]
fn main() -> ! {
    let p = board::init();
    let _usb = board::usb_console(p.USBFS, p.PC16, p.PC17);
    let mut led = Output::new(board::pin!(p, status_led), Level::Low, Default::default());

    loop {
        led.set_high();
        Delay.delay_ms(100);
        led.set_low();
        Delay.delay_ms(900);
    }
}
```

`board::init()` gives you the chip's pins and devices. The macro
`board::pin!(p, status_led)` selects `p.PB12` using the board file.
`Output::new` takes ownership of the pin and starts it low, so D1 starts
off. Trying to use `p.PB12` again would be a compile error.

Keep `_usb` alive even when the program prints nothing. It lets weirdo
request the next upload over USB. The program starts blinking before you open a terminal.

```sh
weirdo build
```

Building leaves the board alone. Review the [first upload instructions](/boards/chiare/#3-upload-over-usb)
before replacing the program on Chiare. Expect one short flash each second.
Swap the two delays and the light stays on for most of that second.

## Use the LED as a level indicator

On Chiare, pad L4 connects to PA0, which can measure a voltage.
For this example, use an input within the board's 0 to 3.3 V range.
Leave the USB power pad RP out of the circuit.

Keep the imports, board module and entry attribute above. Replace
the entire `fn main()` with this version.

```rust
fn main() -> ! {
    let p = board::init();
    let _usb = board::usb_console(p.USBFS, p.PC16, p.PC17);
    let mut led = Output::new(board::pin!(p, status_led), Level::Low, Default::default());
    let mut adc = weird_hal::adc::Adc::new(p.ADC1);
    let channel = adc.configure_pad(0).unwrap(); // PA0

    loop {
        match adc.read(channel) {
            Ok(value) if value >= 2048 => led.set_high(),
            _ => led.set_low(),
        }
        Delay.delay_ms(20);
    }
}
```

The converter returns a number from 0 to 4095. A reading in the upper
half lights D1. A lower reading or a timeout turns it off. A floating
input can give either result. Test with a known signal.

`configure_pad` takes a number at runtime. Unlike the named LED pin,
this call doesn't move `p.PA0`. Keep PA0 free in the rest of the program.

## Pick another peripheral

Want to keep the LED blinking while you wait for USB input?
[Run two tasks with Embassy](/hal/embassy/).

- [Pins and buses](/chips/ch32x035/pins-and-buses/) covers pin numbers, interrupts, UART and SPI. The QFN28 package on Chiare has no usable I2C1 route.
- [Analog inputs](/chips/ch32x035/analog/) covers other channels and touch keys.
- [Timers and PWM](/chips/ch32x035/timers-and-pwm/) explains how to generate pulses without waiting in a loop.
- [USB](/chips/ch32x035/usb/) covers serial data, keyboards and MIDI.
- [All CH32X035 features](/chips/ch32x035/) includes the larger C8T6 package for custom boards.
