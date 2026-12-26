---
title: "Timers and PWM"
---

weird-hal uses three CH32X035 timers for PWM: TIM1, TIM2 and TIM3. The QingKe
core's SysTick counter keeps Embassy time by default. This page covers which timer keeps time, which pads each PWM route
reaches, and complementary PWM for motor bridges.

## Time driver

The `embassy-time-driver` feature uses upstream ch32-hal's SysTick driver, so
TIM2 stays free for PWM. The Arduino runtime and the Rust and Embassy
templates use SysTick.

`time-driver-tim2` selects upstream's TIM2 driver instead. The G8U6 example
board was first qualified with it. The `usbpd` feature implies it,
because upstream's USB-PD PHY reset busy-waits with `ch32_hal::delay::Delay`.
The compact `pd-sink` works with either driver.

:::caution
Upstream's `Delay` reprograms and stops SysTick, the counter Embassy time runs
on. Never call `weird_hal::chip::delay` in a build with the SysTick driver.
Use `embassy_time::{Delay, Timer}` instead. Executor-free `rt` builds have no
time driver and may keep using it.
:::

How SysTick keeps time:

- It is the core's 64-bit counter at HCLK/8, 6 MHz at 48 MHz, with a 64-bit
  compare. That gives six counts per 1 µs Embassy tick, exact at 48 MHz.
- The counter cannot wrap in practice. Reads take the high word twice to
  handle the low word's carry, which happens every 716 s. The counter keeps
  counting in sleep.
- Upstream sets its interrupt to the lowest priority.
- Reading the time divides the 64-bit count in software. It is not much
  slower. On LQFP48 one `Instant::now()` took 3.3 µs and
  one Arduino `micros()` 7 µs, against 4.3 to 6.1 µs for `micros()` with the
  TIM2 driver on earlier builds.
- It costs about 0.7 KB more flash (`board-io`: 25364 against 24632 bytes).
- No other code may touch SysTick.

In exchange you get TIM2's four PWM channels and a second complementary
timer. Both drivers tick at 1 MHz from the same HSI clock, so their accuracy
is the same.

## PWM

`weird_hal::pwm` opens PWM on a pad chosen at run time and returns a channel
that implements the `embedded-hal` `SetDutyCycle`. In Arduino, `analogWrite`
runs 1 kHz PWM on the same routes. On other pins it falls back to a digital
level.

| Timer | Pads |
| --- | --- |
| TIM1 | PB9 to PB12 (remap 2), or PC0/PC3 (remap 3, QFN28) |
| TIM3 | PA6/PA7 (remap 0); PB4 and, on LQFP48, PB5 (remap 1); PA3/PA4 (remap 3) |
| TIM2 | The pads in the next table, unless TIM2 runs the time driver |

[Capture](/ide/build/#record-pins-on-logica) in Weirdo IDE borrows TIM2 while it
records. It refuses to start when your program uses TIM2.

Channels of one timer share its remap and frequency.

### TIM2 routes

A pad with a TIM1 or TIM3 route uses that timer first and falls back to TIM2
when its timer is busy. When a new channel needs a different TIM2 remap, TIM2
switches only if every running channel stays on its pad. Otherwise the open
returns `Busy`.
Without TIM2, `Pwm::open` on a TIM2-only pad returns `Error::Unavailable`, and
Arduino falls back to a digital level.

| Pad | Channel | TIM2 remaps | Notes |
| --- | --- | --- | --- |
| PA0, PA1 | CH1, CH2 | 0, 2 | |
| PA2 | CH3 | 0, 1 | |
| PA3 | CH4 | 0, 1 | TIM3 remap 3 first |
| PB3 | CH3 | 2, 3 | Check for shared loads |
| PB4 | CH4 | 2, 3 | TIM3 remap 1 first |
| PA12, PA13 | CH2, CH3 | 5 | LQFP48 |
| PC0 | CH4 | 5, 6 | QFN28; TIM1 remap 3 first |
| PC14, PC15 | CH2, CH3 | 6 | Withheld when the board configures `[usb_pd]` |

USB-PD builds with the `usbpd` crate keep time on TIM2, so TIM2 PWM is
unavailable in them.

## Complementary PWM

`weird_hal::complementary_pwm::ComplementaryPwm` drives TIM1, or TIM2 when it
is free. It handles CH1 to CH4 and CH1N to CH3N, dead time, the break input
and edge or centre alignment. Duty is normalized as in `weird_hal::pwm`, and each channel
is also an `embedded-hal` `SetDutyCycle`.

The pads select the remap and must all belong to one. When several remaps fit,
the driver uses the lowest. Here is a three-phase bridge configuration.

```rust
let pins = Pins {
    main: [Some(p.PB9.into()), Some(p.PB10.into()), Some(p.PB11.into()), None],
    complementary: [Some(p.PB6.into()), Some(p.PB7.into()), Some(p.PB8.into())],
    break_input: Some(p.PB5.into()),
};
let config = Config { frequency_hz: 20_000, alignment: Alignment::Center, dead_time_ns: 1000, ..Config::default() };
let Ok(mut bridge) = ComplementaryPwm::new(p.TIM1, pins, &config) else {
    panic!("not one TIM1 remap");
};
bridge.set_duty(0, 32768);
bridge.enable(0);
```

| Timer, remap | Pairs (CHx/CHxN) | BKIN | Package |
| --- | --- | --- | --- |
| TIM1, 0 or 2 | PB9/PB6, PB10/PB7, PB11/PB8; remap 2 adds CH4 on PB12 | PB5 | LQFP48. QFN28 without BKIN, because PB5 shares PB1's pad |
| TIM1, 1 | PB9/PA7, PB10/PB0, PB11/PB1 | PA6 | Both |
| TIM2, 0 | PA1/PA22, PA2/PA23; CH1 PA0 and CH4 PA3 alone | PA20 | LQFP48. CH1N is the RST pin |
| TIM2, 2 | PA1/PA22, PB3/PA23 (LQFP48); PA0/PC3 (QFN28) | PA20 (LQFP48) | Both |
| TIM2, 1 or 3 | PA2/PA14 (remap 1), PB3/PA14 (remap 3) | PA9 | LQFP48 |
| TIM2, 5 | PA12/PB12, PA13/PB3 | PB4 | LQFP48 |
| TIM2, 6 | PC14/PB12, PC15/PB3 | PB4 | Both, without `[usb_pd]` |

How the outputs behave:

- Dead time is 0 to 84 µs at 48 MHz and never shorter than requested. The
  call returns the achieved value. The DTG/CKD encoding is the STM32-style one.
- While MOE is off, after `stop()` or a break, every enabled output drives its
  configured idle level, low by default.
- The break input is active low with the pad's pull-up by default. Port B
  pull-downs do not work, so an active-high break on PB5 needs an external
  pull-down.
- After a break, `start()` restarts the outputs once the input is released,
  or `automatic_restart` does so at the next period. `take_break()` reports
  the break.
- The driver never sets the timer's LOCK bits, so the configuration stays
  changeable.

There is no C ABI or Arduino binding yet, and no input capture, pulse
counting, encoder mode or ADC triggering.

## Status

On LQFP48 the timer probe passed with Embassy and Arduino. It measures
pad levels internally. Waveform checks with a scope are still pending.
On QFN28, a separate test of
Arduino PWM on PB12 (TIM1 CH4) read back 25 %, 100 % and 0 % duty.

### Verify your timer configuration

Start with the load disconnected. Confirm the selected remap, output
polarity and idle levels on your PCB. Compare the period and duty at the pad
with the values requested by firmware. For complementary outputs check
dead time on both signals before connecting a power stage.

The results are in the
[timer validation record](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/validation/ch32-timers-2026-11-11.md)
and on the [status page](https://github.com/weirdparts/weirdo/blob/main/docs/reference/chips/ch32x035/status.md).
