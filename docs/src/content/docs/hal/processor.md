---
title: AG32 processor peripherals
description: Choose between processor and FPGA resources. Read timers, check the reset cause, identify the chip and use the hardware watchdog.
---

With a circuit in `weird.toml`, `let board = board::init();` gives you two
groups of devices. Use `board.fabric` for the [circuits you selected](/hal/ag32/).
Use `board.chip` for built-in resources that need no external pin.

## Choose a timer

- **Count time inside your program** with `board.chip.countdown0` through
  `countdown3`. See the [complete timer and LED project](/hal/diretta/).
- **Measure an incoming pulse** with a `gptimer0` through `gptimer4` core.
  Connect an input such as `in0`, configure capture and use `take_capture`.
- **Keep an output running on its own** with `blink` or `pwm`. Use
  [the PWM project](/examples/#diretta) to change the duty cycle from Rust.

The four countdown counters are 32 bits wide. Counters 0 and 1 share one
interrupt source, and 2 and 3 share another. Use `Mode::OneShot` for one
deadline or `Mode::Periodic` to keep reloading. Choose `Prescale::By1`,
`By16` or `By256`. Calculate the tick count as
`bus frequency × seconds / divider`. Pass at least one tick.

## Find out why the board restarted

Read the reset flags before clearing them. This snippet belongs after
initialization, before your main loop. Powering up can set both the
power and pin flags. Use `cause.pin_only()` to check for a reset from
the button alone.

```rust
use weird_hal::chip::system;

let cause = system::reset_cause();
let _watchdog_reset = cause.watchdog() || cause.iwdg();
let _id = system::device_id();
let _flash_bytes = board.chip.flash.capacity();
system::clear_reset_cause();
```

`device_id()` identifies the chip type. Use `board.chip.flash.unique_id()`
for the individual chip. Reading these values leaves your program in flash
unchanged. See [flash boot](https://github.com/weirdparts/weirdo/blob/main/docs/reference/boards/diretta.md#flash-boot)
for persistent projects and the v0 boot limitation.

## Catch a stalled loop

A watchdog restarts the chip if the program stops making progress. Pick
one whose clock fits your application.

| Handle | Start | Keep running |
| --- | --- | --- |
| `board.chip.watchdog` | `start(clock_hz, timeout_ms)` using the bus clock | `feed()`, check `remaining()` |
| `board.chip.iwdg` | `start(timeout_ms)` using the independent clock | Handle the result of `feed()` |

Feed the watchdog after a unit of work succeeds. If an interrupt feeds
it unconditionally, a stalled main loop can go unnoticed. A reset ends
a temporary SRAM session.

## Other internal devices

| Handle or module | What to do with it |
| --- | --- |
| `board.chip.rtc` | Start the real-time counter with a clock source and divider, read `counter()` or call `set_alarm`. Check which oscillator your board has. |
| `board.chip.dma` | [Copy buffers and move serial data](/hal/interrupts/#dma) while the CPU does other work. Keep buffers alive until the transfer finishes. |
| `board.chip.crc` | Call `crc32(bytes)` to compute a checksum, or `configure`, `write` and `value` for a custom format. |
| `weird_hal::chip::system` | Read `boot_mode()` and `clock_source()`. Configure a wake source before sleeping. |
| `weird_hal::chip::irq` | [Enable a peripheral interrupt](/hal/interrupts/) and acknowledge it in the handler. |

See the [AG32 driver source](https://github.com/weirdparts/weirdo/tree/main/crates/weird-hal-agm/src)
or [build the API reference](/hal/api/) for method signatures and error types.
