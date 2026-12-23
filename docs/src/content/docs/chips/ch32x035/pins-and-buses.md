---
title: "Pins and buses"
---

This page covers digital I/O on the CH32X035: which pins you can use, pin
interrupts, and the USART, I2C1 and SPI1 routes. The ADC is on the
[analog page](/chips/ch32x035/analog/) and PWM on
[timers and PWM](/chips/ch32x035/timers-and-pwm/).

## Pins you can use

The board definition accepts each package's bonded GPIO names. Some pins have
another job first:

| Pins | Used for | Free when |
| --- | --- | --- |
| PC16, PC17 | USB D- and D+ | The board has no USB console |
| PC18, PC19 | SWD (SDIO, SDCK) | Never for ordinary GPIO. Only a [`[pioc]`](/chips/ch32x035/pioc/) section with `release_swd = true` can take them |
| PC14, PC15 | USB-PD CC1, CC2 | The board has no `[usb_pd]` section |
| PA21 (LQFP48) | RST input | The option bytes make it a GPIO and the board declares `[option_bytes] reset_pin = "gpio"` ([option bytes](/chips/ch32x035/option-bytes/)) |

That leaves 23 GPIO on QFN28 and 41 on LQFP48, or 42 with PA21 as a GPIO.

Weirdo generates helpers for named pins in the board definition. On
[Chiare](/boards/chiare/), D1 is an active-high LED on PB12.

```toml
[pins.status_led]
pin = "PB12"
active_high = true
```

In Rust, `board::pin!(p, status_led)` gives you the pin and
`board::STATUS_LED_ACTIVE_HIGH` its polarity. In Arduino, the same pin is
`WEIRD_PIN_STATUS_LED` and `WEIRD_PIN_STATUS_LED_ACTIVE_HIGH`.

### Arduino pin numbers

Arduino pin numbers are pad IDs, `port * 32 + pin`. PA10 is 10, PB3 is 35 and
PC7 is 71. A sketch can use any of the package's pins except the reserved ones
above. `pinMode`, `digitalRead`, `digitalWrite`, `millis`, `micros` and the
delays work on every offered pin and need no executor.

The Arduino runtime keeps one handle per pin a sketch touches. The CH32 handle
table has 48 entries, enough for every LQFP48 GPIO plus the console, watchdog,
storage, UART, I2C and SPI.

### Pull-downs do not hold everywhere

Input pull-ups work on every pin. The pull-downs on port B, PC0 and, on
LQFP48, PA16 to PA23 had no visible effect on either tested chip. An undriven
line drifted low only through leakage, after about 150 ms or not at all.
Pull-downs on PA0 to PA15 worked.

:::caution
Do not rely on a pull-down to hold an input low on port B, PC0 or PA16 to
PA23. The input floats. Fit an external resistor.
:::

X035 GPIO has no open-drain output mode.

## Pin interrupts

The `gpio-irq` feature enables `weird_hal::gpio_irq`, which runs edge
callbacks on EXTI lines 0 to 23. Line n serves pin n of one port at a time, so PA1 and PB1 share
line 1. Lines 16 to 23 carry PA16 to PA23, which only LQFP48 bonds.

`gpio-irq` defines the EXTI interrupt handlers, so you cannot combine it with
upstream's async `ExtiInput`. To use `ExtiInput`, enable `async-exti`
instead.

In Arduino, `attachInterrupt` supports `RISING`, `FALLING` and `CHANGE`.
`LOW` and `HIGH` return `WEIRD_NOT_SUPPORTED`. On LQFP48 it also works on
PA16 to PA23. `noInterrupts` and `interrupts` work, but USB and 1200-baud ROM
entry stop while interrupts are masked.

## UART

USART1 to USART4 are available on the routes each package bonds. The table
leaves out routes over the USB or SWD pins.

| USART | QFN28 (TX/RX) | LQFP48 (TX/RX) |
| --- | --- | --- |
| `usart1` | PB10/PB11 | PB10/PB11, PA10/PA11, PA7/PB2 |
| `usart2` | PA2/PA3 | PA2/PA3, PA20/PA19, PA15/PA16 |
| `usart3` | PB3/PB4 | PB3/PB4 |
| `usart4` | PB0/PB1 | PB0/PB1, PA5/PA9, PB9/PA10 |

There are three ways to use them:

- The `buffered-uart` feature enables `weird_hal::uart`. It runs USART1 to
  USART4 on a route chosen at run time, with a 64-byte interrupt-driven RX
  ring. It defines the USART interrupt handlers, so you cannot combine it with
  upstream's async USART driver.
- In Arduino, `weird::Uart` calls `begin(n, tx, rx, baud)` with pad IDs, for
  example `begin(2, 2, 3)` for USART2 on PA2/PA3 or `begin(2, 15, 16)` for
  PA15/PA16.
- A board can use a USART as its console. See below.

### UART console

Set `console.peripheral` to `usart1` through `usart4`, and `console.tx` and
`console.rx` to one route's pair:

```toml
[console]
peripheral = "usart2"
baud = 115200
tx = "PA15"
rx = "PA16"

[upload]
reset = "manual-isp"
```

`board::uart_console(p.USARTn, rx, tx)` returns a blocking upstream `Uart` with
the route's AFIO remap applied. A UART console needs
`upload.reset = "manual-isp"`, because 1200-baud entry requires the USB
console. Pick a baud rate the CPU clock can reach within 2 %.

## I2C

I2C1 is available on LQFP48 only, at PA10 SCL / PA11 SDA or PA13 SCL / PA14
SDA. QFN28 bonds I2C1 only on PC16 to PC19, which are the USB and SWD pins,
so weirdo refuses `[buses.i2c1]` there. An I2C pull-up on PC17 at power-on
would also select the ROM loader.

Declare the bus to get `board::i2c1` and the Arduino `Wire` default:

```toml
[buses.i2c1]
scl = "PA10"
sda = "PA11"
frequency_hz = 100000
```

`frequency_hz` is 100000 or 400000. The board needs external pull-ups.

```rust
let mut i2c = board::i2c1(p.I2C1, p.PA10, p.PA11);
```

`weird_hal::i2c::I2c` implements the `embedded-hal` `I2c` trait and adds
`probe`, held segments and `cancel`. The I2C alternate function drives the
pads itself, as in WCH's examples.

Without pull-ups the lines float low. The controller reports a busy bus, and a
transaction fails at once with `Error::Bus` (Arduino code 4) instead of timing
out. Each bus phase is otherwise bounded at about 25 ms. On an error the
driver sends STOP, resets the controller and clocks a stuck target free.

In Arduino, `Wire` runs I2C1 at 100 or 400 kHz. It binds to `[buses.i2c1]`
when the board declares it. Otherwise, call `setPins(scl, sda)`. On QFN28,
using `Wire` is a compile error.

### Async master and target mode

The `i2c-irq` feature adds interrupt-driven modes on the same routes. It
defines the I2C1_EV and I2C1_ER handlers, so you cannot combine it with
upstream's async I2C binding.

| API | Behavior |
| --- | --- |
| `embedded_hal_async::i2c::I2c` for `weird_hal::i2c::I2c` (needs `embassy`) | The interrupt handler does the byte work, including the NACK and STOP or repeated START after the second-to-last byte. It produces the same frames, held segments (`segment_async(.., stop = false)`) and error recovery as the blocking driver, which shares its frame planner. Each bus event must follow the last within 25 ms or the call fails with `Timeout`. A dropped future resets the bus. Address-only probes stay blocking |
| `weird_hal::i2c::Target::new(i2c, scl, sda, address, Handler { receive, request, context })` | A seven-bit target at 0x08 to 0x77. `receive` gets the controller's bytes at STOP or repeated START. An address-only write gives zero bytes. `request` fills the reply when the controller reads. Both run in the interrupt with interrupts masked, and the target stretches SCL while `request` runs. Buffers hold 64 bytes each way (`TARGET_BUFFER`). The target acknowledges and drops extra received bytes, and reads past the reply return 0xff. No general call, 10-bit or dual address |
| `weird_i2c_target_open`, Arduino `Wire.begin(address)`, `onReceive`, `onRequest` | The same target. Arduino callbacks run from the interrupt as on AVR, and `Wire.write()` inside `onRequest` builds the reply. The FFI `i2c-target` feature enables `i2c-irq`. Arduino links it only into sketches that call `Wire.begin(address)` ([flash budget](/chips/ch32x035/flash-budget/)) |

I2C does not use DMA. At 400 kHz a byte takes 22 µs, so one interrupt per byte
costs little. DMA reception on this controller needs special cases for the
last byte and for one- and two-byte reads. The held-segment behavior would
have to be proved again against each of them. DMA1 channels 6 (TX) and 7 (RX)
stay free.

## SPI

SPI1 runs as a master on these routes. They come from the pin table in the
CH32X035 datasheet V1.3, where the number after `_` in the remap column is the
AFIO value:

| Remap | SCK | MOSI | MISO | NSS | Offered |
| --- | --- | --- | --- | --- | --- |
| 0 | PA5 | PA7 | PA6 | PA4 | QFN28 and LQFP48 |
| 1 | PB15 | PA9 | PA8 | PB21 | No. PB15 and PB21 are bonded only on LQFP64M |
| 2 | PA11 | PA10 | PA9 | PA12 | LQFP48. QFN28 does not bond PA9 to PA11 |
| 3 | PC5 | PC7 | PC6 | PC4 | No. PC4 and PC5 are bonded only on LQFP64M |

ch32-metapac 0.1.2 omits the remap 2 SCK pin. The datasheet gives PA11.

`weird_hal::spi::Spi` implements the `embedded-hal` `SpiBus`. Clocks are
48 MHz divided by 2 to 256, never above the requested rate. Your application
drives chip select from any GPIO. On QFN28, SPI is offered only through
`weird_hal::spi`, not through Arduino.

A board can declare its route. Weirdo then generates
`board::spi1(p.SPI1, sck, mosi, miso)` and makes it the Arduino `SPI` default:

```toml
[spi.spi1]
sck = "PA11"
mosi = "PA10"
miso = "PA9"
```

On LQFP48, remap 2 conflicts with `[buses.i2c1]` on PA10/PA11.
Choose another route if both buses are present.

### DMA and async

`Spi::with_dma(p.DMA1_CH2, p.DMA1_CH3)` adds SPI1's fixed DMA requests, RX on
channel 2 and TX on channel 3 (from ch32-metapac and WCH's SPI_DMA example).
With DMA channels:

- Blocking transfers of 16 bytes or more whose buffers are all in SRAM use DMA
  and poll the channel counter, so they also work with interrupts masked. The
  buffers stay borrowed until the hardware is done. Transfers of data in
  flash use polling.
- With the `async` feature, `Spi` implements `embedded_hal_async::spi::SpiBus`
  and awaits the TX channel's completion interrupt. Dropping the future stops
  both channels before the driver releases the buffers. Without DMA channels,
  the async methods complete by polling.
- If RX DMA falls behind and loses a byte, the transfer fails with
  `Error::Overrun` instead of hanging.

### Arduino SPI

On LQFP48, `SPI` drives SPI1 on PA5/PA7/PA6, or on PA11/PA10/PA9 with
`setPins(11, 10, 9)` or a `[spi.spi1]` route. It supports modes 0 to 3. The
runtime gives SPI1 both DMA channels, so `SPI.transfer(buffer, n)` and
`weird_spi_transfer` use DMA for 16 bytes or more. A failed DMA transfer
reports 0 completed bytes. On QFN28, `SPI` returns `WEIRD_NOT_SUPPORTED`.

### Not implemented

- SPI target (slave) mode. It needs a chip-select input and a reply queued
  before the controller clocks it out. ArduinoCore-API has no interface for
  it, and there is no second SPI controller here to test against.
- 16-bit SPI frames.
- SPI remaps 1 and 3.

## Status

In a G8U6 bench test, Arduino hardware tests covered pin interrupts (PA0
on both edges, falling and detach; PB11 on EXTI15_8). They also covered
buffered UART on USART2 at 1200 baud (TX on PA2, RX bytes injected on PA3).
GPIO output there still awaits a visual LED check, though PWM and ADC on the
same pins work. The UART console (`board::uart_console`) is build-only on both parts,
including the LQFP48 remapped routes.

On LQFP48 with nothing wired, a self-test passed nine USART routes on
USART1 to USART4, EXTI on PA12 and PA16 to PA23, and SPI1 MISO, MOSI and SCK
levels in modes 0 and 2. SPI DMA (including 4096 bytes at 24 MHz), async SPI,
remap 2 pad levels and the async I2C error path also passed. I2C with a real
target, I2C target data and SPI data loopback still need wiring. Target mode
is build-only beyond its register setup.

See [status](https://github.com/weirdparts/weirdo/blob/main/docs/reference/chips/ch32x035/status.md) and the
[bus validation record](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/validation/ch32-buses-2026-11-11.md),
which lists the probes and the wired tests still to run.
