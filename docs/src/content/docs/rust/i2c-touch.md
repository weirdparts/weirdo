---
title: "I2C and touch"
---

The D121 I2C driver, `chip::i2c::I2c<N>`, implements `embedded_hal::i2c::I2c`
for seven-bit controller transactions at a nominal 100 or 400 kHz. Any
`embedded-hal` I2C driver can use it. The example assumes a
[custom D121 definition](/hal/board-files/#d121-wiring) with
`[buses.i2c1]` and `[touch]` matching the GT911 wiring and reset polarity.

## Read touches

This Embassy program prints every contact the GT911 reports. It uses the
[`weird-gt911`](https://github.com/weirdparts/weirdo/tree/main/crates/weird-gt911)
driver from the SDK. Add it to `Cargo.toml`:

```toml
[dependencies]
weird-gt911 = { path = "vendor/weird-hal/crates/weird-gt911" }
```

```rust
#![no_std]
#![no_main]

#[allow(dead_code)]
mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}
use core::fmt::Write as _;
use weird_hal as hal;
use hal::time::Timer;

struct Line<'a>(&'a mut board::Console);
impl core::fmt::Write for Line<'_> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        self.0.write_blocking(s.as_bytes());
        Ok(())
    }
}

#[embassy_executor::main(entry = "hal::entry")]
async fn main(_spawner: embassy_executor::Spawner) {
    let mut p = board::init().unwrap();
    let mut uart = board::console(p.console, &mut p.pins, board::CONSOLE_BAUD)
        .unwrap()
        .unwrap();
    let mut touch = board::touch::take(p.touch_bus, &mut p.pins).unwrap().unwrap();
    let (address, width, height) = (board::touch::ADDRESS, board::touch::WIDTH, board::touch::HEIGHT);
    weird_gt911::initialize(&mut touch.bus, address, width, height).unwrap();
    loop {
        if let Some(contacts) = weird_gt911::poll(&mut touch.bus, address, width, height).unwrap() {
            for contact in contacts.iter() {
                let _ = writeln!(Line(&mut uart), "id {} at {},{}\r", contact.id(), contact.x(), contact.y());
            }
            if contacts.is_empty() {
                let _ = writeln!(Line(&mut uart), "released\r");
            }
        }
        Timer::after_millis(10).await;
    }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        core::hint::spin_loop();
    }
}
```

Enter download mode, run it with `weirdo run --initiate`, and touch the
screen.

## The board's touch helper

`board::touch::take(p.touch_bus, &mut p.pins)` claims I2C1, its SCL and SDA
pins, the GT911 reset pin and the interrupt pin, and runs a blocking reset
sequence:

1. Reset goes low for 10 ms.
2. The helper drives the interrupt pin low for 2 ms, which selects address
   `0x5d`.
3. Reset goes high for 5 ms, then becomes an input with a pull-up.
4. The interrupt pin stays low for another 50 ms, then becomes an input with a
   pull-up.

It returns `Option<Result<Touch, i2c::Error>>`. The result is `None` when a pin
is already taken, and `Err` when the controller rejects the configuration.
`try_take` reserves all four pins together and gives the controller back on
failure, so you can retry.

`Touch` holds the bus as `touch.bus` and the readable interrupt input as
`touch.interrupt`. It keeps the reset pin private. `into_parts()` hands the
bus and both control pins to another adapter. Polling does not need a GPIO
interrupt. The released control pins use weak internal pull-ups.

`board::touch::ADDRESS` is `0x5d`. `board::touch::WIDTH` and `HEIGHT` are the
controller's coordinate bounds, for example 480 and 272 on a matching panel.

| Function | D121 pad |
| --- | --- |
| I2C1 SCL | PA2, function 4 |
| I2C1 SDA | PA3, function 4 |
| GT911 reset | PD23 |
| GT911 interrupt and address select | PD22 |

## The GT911 driver

`weird-gt911` reads contact reports with fixed storage and no executor.

- `initialize(bus, address, width, height)` checks the configured panel
  dimensions, enters normal mode, verifies the product ID and clears stale
  status. It reads the existing GT911 configuration and never rewrites it. It
  returns `InitError::Dimensions` when the stored size differs from the one
  you pass.
- `poll(bus, address, width, height)` returns `Ok(None)` when no fresh report
  is ready. Keep the last contacts in that case. A fresh report with zero
  contacts means every finger lifted.
- Each report holds up to five contacts with tracking IDs 0 to 15 and
  coordinates below 4096. `Contacts::iter()` yields contacts with `id()`, `x()`
  and `y()`.
- Reads use a fixed 40-byte buffer. The driver does not acknowledge a failed
  data read. Invalid counts, duplicate IDs and out-of-range coordinates return
  `Error::InvalidReport`, never a partial frame. Once the driver has read a
  report's data completely, it acknowledges the report and then validates it.

The driver does not expose contact area, keys or gestures. After an I2C error,
the application decides whether to retry, reset the controller or stop.

Neither the root HAL nor the D121 backend depends on a touch driver. Another
GT911 crate works too. The standalone touch diagnostic uses
[gt911 0.3.0](https://github.com/ninjasource/gt911) as an optional dependency.

## Use the I2C bus directly

The touch bus is a normal `embedded-hal` I2C bus. This reads the GT911 product
ID at 400 kHz:

```rust
use weird_hal::embedded_hal::{digital::InputPin as _, i2c::I2c as _};

let mut touch = board::touch::take(p.touch_bus, &mut p.pins).unwrap().unwrap();
touch.bus.set_frequency(400_000).unwrap();
let mut id = [0u8; 4];
touch.bus.write_read(board::touch::ADDRESS, &[0x81, 0x40], &mut id).unwrap();
let report_ready = touch.interrupt.is_high();
```

To open a controller yourself, pass its instance and two pins:

- `I2c::new(instance, scl, sda)` configures 100 kHz.
- `I2c::try_new_with_frequency(instance, scl, sda, hz)` accepts 100,000 or
  400,000 and returns the instance and pins on failure.
- `set_frequency(hz)` changes the rate later.
- `free()` stops the controller and returns the instance and pins. If the
  controller fails to disable, `free()` keeps the whole owner. That way nothing
  can reuse the pins while the hardware may still drive the bus.

| Controller | SCL and SDA routes |
| --- | --- |
| I2C0 | PA0/PA1, PA8/PA9 |
| I2C1 | PA2/PA3, PC4/PC5, PD2/PD3, PD4/PD5 |

For example, reserve PA0/PA1 for UART0 and route I2C1 to PA2/PA3.
Board definitions describe buses under `[buses.i2cN]`, and the generated
`board::buses::i2cN` helpers open them. Board TOML bus declarations currently
require 100 kHz.

The bus needs external pull-ups. The controller clock is the D12x fixed 24 MHz
APB1 source. Before it configures pins, the driver checks that the documented
version register reads `0x100`.

## Transaction behavior

- The driver joins consecutive operations in the same direction without a
  restart.
- A change of direction produces a repeated start. Only the final byte requests
  STOP.
- Reads keep one byte outstanding at a time. That gets larger buffers past the
  eight-byte receive FIFO limit. A read completes only after STOP, with the
  controller idle.
- Address or data NACK and arbitration loss map to the standard
  `embedded-hal` error kinds. Other hardware aborts keep their source bitmask.
- Each whole transaction has a 100 ms limit, including clock stretching.
  Cleanup requests an abort when needed and waits at most 1 ms for the
  controller to disable. If cleanup fails, that owner faults permanently and
  refuses further transactions.
- The driver rejects empty buffers in a transaction before any bus activity.
  An empty operation list does nothing.
- `segment(address, operations, stop)` with `stop` false holds the bus for
  another segment to the same address. Finish with STOP, call `cancel()`, or
  release the controller with `free()`.

Standard mode uses HCNT 110, LCNT 119 and a spike length of 2. That gives a
nominal 5 us high and 5 us low, before line rise and fall times. Fast mode
uses HCNT 18 and LCNT 31.

### Address probes

The controller cannot send an address without data. The `i2c-probe` feature
adds `probe(address)`, which works around this. It first aborts any held
transaction. It then bit-bangs the controller's own pins through
`bitbang-hal-ng` at up to 100 kHz, sends an address-only write with STOP, and
restores the hardware pin mux. Regular transfers still use the hardware
controller.

### Not supported

The driver does not implement ten-bit addressing, async I2C or bus recovery.
Running both controllers at the same time has not been qualified.

## Datasheets

[Datasheets](/reference/datasheets/)

## Status

On D121BAV, I2C1 on PA2/PA3 passed GT911 identity, coordinate, drag and
release checks. Arduino and MicroPython transfers passed at 100 and 400 kHz.
Onboard coverage includes scans, address probes, held transactions
and repeated-start reads against the touch controller. I2C0, other routes and
external devices remain untested. Register sources are the
[D12x user manual](https://aicdoc.artinchip.com/out/downloads/D12x_User_Manual.pdf),
sections 4.1, 8.1 and 12.3, and the
[Luban-Lite I2C definitions](https://github.com/artinchip/luban-lite/blob/77fbe30dd2de366fae702ece84e1694153d94591/bsp/artinchip/include/hal/hal_i2c.h).

See the [touch diagnostic](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/firmware/d121/README.md#sram-touch-diagnostic).
