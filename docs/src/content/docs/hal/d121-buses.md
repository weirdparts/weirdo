---
title: D121 serial buses
description: Pick the right UART, I2C, SPI or QSPI route on a custom D121 board and read a register using embedded-hal.
---

Start with the [D121 serial project](/hal/d121/). Keep UART0 free for
the console while you bring up a second device. Check the pins against
the schematic first. Some pins appear in more than one row.

## Pick a route

| Peripheral | Pin order | Available routes |
| --- | --- | --- |
| UART0 to UART3 | TX, RX | UART0 PA0/PA1, UART1 PA2/PA3, UART2 PA4/PA5, UART3 PB10/PB11 |
| I2C0 | SCL, SDA | PA0/PA1 or PA8/PA9 |
| I2C1 | SCL, SDA | PA2/PA3, PC4/PC5, PD2/PD3 or PD4/PD5 |
| SPI1 | SCK, MOSI, MISO | PB4/PB5/PB1 or PB9/PB8/PB7 |
| QSPI0 | Fixed group | PB0 through PB5 |

A board with UART0 on PA0/PA1 can use I2C0 on PA8/PA9. If your display
or flash already uses a pin, choose another complete route. The generated
board module reserves devices assigned to the console or touch driver.

## Read a register over I2C

This example uses a minimal D121 Rust project with no touch device.
Use a board with external pull-ups on PA8 and PA9. The device address
and register depend on your sensor. Check its datasheet for the correct
seven-bit address, register number and response length.

In the generated `src/main.rs`, keep `let mut p = board::init().unwrap();`
and the console setup. Add this helper outside `main`.

```rust
fn read_register<B: weird_hal::embedded_hal::i2c::I2c>(
    bus: &mut B,
    address: u8,
    register: u8,
) -> Result<u8, B::Error> {
    let mut response = [0];
    bus.write_read(address, &[register], &mut response)?;
    Ok(response[0])
}
```

After `let mut delay = hal::chip::timer::Delay;`, take the pins and create the bus.

```rust
use weird_hal::chip::{gpio::Port, i2c::I2c};

let [scl, sda] = p.pins.take_many([(Port::A, 8), (Port::A, 9)]).unwrap();
let mut bus = I2c::new(p.i2c0, scl, sda).unwrap();
```

For a sensor whose address is `0x48` and whose register `0x01` returns
one byte, use this loop in place of the generated greeting.

```rust
loop {
    match read_register(&mut bus, 0x48, 0x01) {
        Ok(value) => uart.write_all(&[value]).unwrap(),
        Err(_) => uart.write_all(b"read failed\r\n").unwrap(),
    }
    delay.delay_ms(1000);
}
```

The console receives one raw byte on success. Use a hex viewer if the
register holds a number outside the printable character range. The transaction writes
the register number, sends a repeated start, then reads one byte.
Handle the result before using the byte. A missing acknowledgement can
mean the device is absent or the address is wrong.

`I2c::new` selects 100 kHz. Use `try_new_with_frequency` for 400 kHz
and to recover the controller and pins if initialization fails.
The D121 driver is blocking and supports seven-bit addresses. See
[I2C and touch](/rust/i2c-touch/) for a complete driver integration.

## Configure SPI1

This alternative uses the second route, leaving PB0 through PB5 free
for QSPI. Add it after initialization in a minimal project.

```rust
use weird_hal::chip::{gpio::Port, spi::Spi};

let [sck, mosi, miso] = p.pins.take_many([
    (Port::B, 9), (Port::B, 8), (Port::B, 7),
]).unwrap();
let mut spi = Spi::try_new(p.spi1, sck, mosi, miso).ok().unwrap();
let actual_hz = spi.configure(1_000_000, 0, false).unwrap();
assert!(actual_hz <= 1_000_000);
```

This requests 1 MHz, mode 0, most significant bit first. The assertion stops
the example if the bus would run faster than 1 MHz. Use your device's limit. The bus implements
`weird_hal::embedded_hal::spi::SpiBus`. Manage the device's chip-select pin
separately. For a driver that expects `SpiDevice`, use an adapter such as
`embedded_hal_bus::spi::ExclusiveDevice` with an output pin and a delay.

## QSPI and serial flash

`weird_hal::chip::qspi::Qspi::from_runtime(p.qspi, &mut p.pins)` takes
the fixed pins as a group. `command` sends command bytes and receives
a response. The HAL uses a single data lane in this mode. The `nor`
feature adds the flash driver and storage traits. Check the
[board's flash layout](/hal/board-files/#nor-flash) before writing.
The SPI transfer paths still need electrical qualification on hardware.
