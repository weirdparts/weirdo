---
title: Diretta in Rust
description: Connect Rust to a circuit in the AG32 FPGA. Use a hardware timer to control the LED and learn where to find other peripherals.
---

In the [first project](/boards/diretta/), the FPGA blinked the light on
its own. This time the processor will choose when to switch the light.
You'll use two parts of the chip together.

- A **GPIO** circuit in the FPGA gives Rust control of a pin.
- A **timer** in the processor tells Rust when half a second has passed.

## Connect the pin

Start a new project so the original blink circuit won't be driving D2.

```sh
weirdo init diretta-rust --board diretta
cd diretta-rust
```

Append this circuit to `weird.toml`.

```toml
[env.prototype.fabric.cores.lights]
core = "gpio"
pins = { p0 = "IO18" }
```

You chose the name `lights`. Weirdo uses that name to generate a Rust
field, `board.fabric.lights`. The circuit's first connection, `p0`,
now leads to IO18, the pin wired to D2.

## Switch the LED from Rust

Replace `src/main.rs` with this program.

```rust
#![no_std]
#![no_main]

use weird_hal::chip::countdown::{Mode, Prescale};

#[allow(dead_code)]
mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}

#[weird_hal::entry]
fn main() -> ! {
    let board = board::init();
    let mut lights = board.fabric.lights;
    let mut timer = board.chip.countdown0;
    lights.write(0);
    lights.set_outputs(0b0000_0001);
    timer.start(board::FABRIC_CLOCK_HZ / 2, Prescale::By1, Mode::Periodic, false);

    let mut on = false;
    loop {
        if timer.expired() {
            timer.clear();
            on = !on;
            lights.set(0, on);
        }
    }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        core::hint::spin_loop();
    }
}
```

`set_outputs` takes a bit mask. Bit zero is the only bit set, so only
`p0` drives a pin. `set(0, on)` takes the pin **number**.
Here that number is 0, even though the physical pin is IO18.

The timer counts bus clock ticks. At the starter project’s 20 MHz, ten million
ticks take half a second. `Periodic` reloads the counter automatically.
The last argument disables interrupts, so the loop checks the timer
itself and clears its flag after each change.

## Build and try it

Connect Diretta over USB-C. In your project folder, run

```sh
weirdo run
```

To [save this program](/hal/diretta-usb/),
use `weirdo flash`.

Expect one complete blink per second. Change the divisor from `2` to `4`
for two blinks per second. This version depends on the loop checking
the timer often enough. Use the independent `blink` core if your program
might spend a long time waiting on another device.

## Where do I find a driver?

| Task | Where to start |
| --- | --- |
| Connect a pin to UART, SPI, I2C, CAN, a timer or an analog peripheral | [Circuit names, pin roles and Rust handles](/hal/ag32/#fabric-cores) |
| Use a timer, read the chip ID or feed a watchdog | [Processor peripherals](/hal/processor/) |
| Print messages to the computer | [Serial adapter or USB](/hal/ag32/#console) |
| Set the LED brightness | [PWM example](/examples/#diretta) |
| Design a new circuit | [Add your own Verilog or VHDL](/hal/verilog/#your-own-verilog) |

With no circuits selected, the generated module has no `lights` field.
Keep the circuit definition and Rust code together in your project.
