---
title: Run two tasks on Chiare
description: Use Embassy to echo data over USB while a timer blinks the onboard LED.
---

Make Chiare echo each byte you send over USB. Keep D1 blinking even
when the computer sends nothing. This is a good use for **Embassy**,
a library that lets Rust switch between tasks as they wait.

## Create an Embassy project

Start in the folder where you keep your projects. The Embassy template
includes the executor that runs the tasks and a timer driver for the chip.

```sh
weirdo init chiare-async --board chiare --runtime embassy
cd chiare-async
```

The preset names D1 `status_led` and connects it to PB12.
You can see the wiring in `boards/chiare.toml`.

## Give each task its own device

Replace `src/main.rs` with this program.

```rust
#![no_std]
#![no_main]

use weird_hal::{
    chip::gpio::{Level, Output},
    embedded_io_async::{Read, Write},
    time::Timer,
};

pub mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}

#[embassy_executor::task]
async fn blink(mut led: Output<'static>) {
    loop {
        led.set_high();
        Timer::after_millis(100).await;
        led.set_low();
        Timer::after_millis(900).await;
    }
}

#[embassy_executor::main(entry = "weird_hal::entry")]
async fn main(spawner: embassy_executor::Spawner) -> ! {
    let p = board::init();
    let led = Output::new(board::pin!(p, status_led), Level::Low, Default::default());
    spawner.spawn(blink(led).unwrap());

    let mut console = board::usb_console(p.USBFS, p.PC16, p.PC17);
    let mut buffer = [0; 64];
    loop {
        match console.read(&mut buffer).await {
            Ok(n) if n > 0 => {
                let _ = console.write_all(&buffer[..n]).await;
            }
            _ => Timer::after_millis(10).await,
        }
    }
}
```

`main` initializes the chip once. It hands the LED to `blink` and keeps
the USB console. The LED task owns its pin for the life of the program,
which is what `'static` means here.

When `blink` waits for the timer, `.await` lets the executor run `main`.
When `main` waits for a byte, the timer can wake `blink`. The short delay
on an empty read or an error gives the other task time to run even if the
console is disconnected.

## Try it

```sh
weirdo build
```

Follow [Chiare's USB upload instructions](/boards/chiare/#3-upload-over-usb)
and run `weirdo monitor`. D1 should flash once a second. Send a short
message and look for the same text coming back. Leave the terminal idle.
D1 should keep flashing.

Try changing `900` to `100`. Each cycle now takes 200 ms. You can still
send text between flashes. Use [asynchronous timers](/rust/) for waits
like these. A blocking delay would keep the other task waiting, too.
