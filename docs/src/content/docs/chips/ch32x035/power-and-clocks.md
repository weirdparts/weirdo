---
title: "Power and clocks"
---

You can lower the CH32X035's CPU clock and put it to sleep, stop or standby
from Rust, Arduino or C.

:::caution
**Build-only**

Clock and low-power support is build-only. None of it has run on hardware
yet. The
[self-test procedure](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/runtime-probes/ch32-power-selftest/README.md)
lists the pending checks.
:::

## CPU clock

`[clocks] cpu_hz` in the board definition sets HCLK, which is the 48 MHz HSI
divided by the AHB prescaler:

```toml
[clocks]
cpu_hz = 24000000
```

Supported values are 48 MHz (the default), 24, 16 and 8 MHz. The generated
`board::init()` programs the prescaler, and `board::CPU_HZ` holds the result.

Weirdo refuses other HSI divisions (12, 9.6, 6, 3 MHz and below). The Embassy
time driver needs exact 1 MHz ticks. Only multiples of 8 MHz give them for both
TIM2 (an integer prescaler) and SysTick (HCLK/8). The board check also
refuses:

| Combination | Reason |
| --- | --- |
| USB console below 48 MHz | USB FS needs HCLK = 48 MHz. Arduino and the templates use the USB console, so they stay at 48 MHz |
| `[usb_pd]` at 16 or 8 MHz | WCH defines BMC timing for 48, 24 and 12 MHz |
| UART console baud not reachable | BRR = HCLK / baud must be at least 16 and within 2 % |

The compact USB-PD sink also checks for 48 MHz when it starts.

What follows the clock:

- UART, I2C, SPI, PWM, USB-PD and the time driver take their rates from
  `rcc::clocks()`.
- The watchdog and the AWU wake-up timer count HSI/1024 and do not change.
- The I2C and SPI timeout budgets are loop counts, so they get longer at lower
  clocks.
- The ADC keeps its divide-by-8 setting. WCH documents the ADC clock as
  SYSCLK/n, and SYSCLK is the undivided HSI. If the ADC actually follows HCLK,
  then at an 8 MHz CPU clock it runs at 1 MHz, below the datasheet's 3 MHz
  minimum. The clock
  self-test measures this.

A lower clock saves less than you might expect. The datasheet's run current
falls only from 4.2 mA at 48 MHz to 2.2 mA at 8 MHz, or from 3.0 to 2.0 mA
with peripherals off. Sleeping saves more.

## Sleep, stop and standby

`weird_hal::power` provides three modes:

| Mode | Wakes on | Keeps running | Datasheet typical |
| --- | --- | --- | --- |
| `sleep()` (WFI) | Any enabled interrupt | Everything except the CPU clock, including USB and time | 1.8 to 3.0 mA at 48 MHz |
| `stop(&wake)` | EXTI: pins on lines 0 to 23, PVD, AWU timer | SRAM, registers, GPIO levels, IWDG | 75 µA; about 530 µA with the IWDG or AWU on |
| `standby(&wake)` | Same as stop | Same as stop, with the regulator in low-power mode | 51 µA; 528 µA with the AWU on |

```rust
use weird_hal::power::{self, Edge, Wake};
let wake = Wake::new().pin(0, Edge::Falling)?.after_ms(5_000)?; // PA0 or 5 s
let reason = power::stop(&wake)?;
if reason.timer() { /* timed out */ }
```

All three calls block. The CH32 Embassy templates use the polling
`platform-spin` executor, so an idle executor never sleeps on its own. A stop
or standby called from a task holds up every other task until it wakes.

### Wake sources

- `Wake::after_ms` uses the AWU, which counts HSI/1024 (46.875 kHz) with a
  6-bit window. The window rounds a timeout to within 2 % up to 10 s and
  4.5 % above that. The HSI's own ±2.6 % adds to this. The driver splits
  timeouts longer than about 82.6 s into several AWU periods.
- The AWU and IWDG keep part of the HSI running, so a timed stop draws about
  seven times as much as one woken only by a pin.
- A pin wake needs a pad you own and have configured as an input. A line
  already enabled through `gpio_irq` keeps its owner's edges, and its callback
  still runs after wake-up.
- `vdd_below(PvdLevel::V3_0)` compares VDD against the PVD thresholds of 2.1,
  2.3, 3.0 and 4.0 V. `Wake::pvd` wakes on a crossing.

### Arduino and C

Arduino has `weird::sleep()`, `weird::deepSleep(ms)`,
`weird::deepSleep(ms, pin, FALLING)`, `weird::standby(ms)`,
`weird::standby(ms, pin, mode)` and `weird::vddBelow(mv)`. Pin modes are
`RISING`, `FALLING` or `CHANGE`, and `ms = 0` means no timer. Deep sleeps
return `WEIRD_WAKE_TIMER`, `WEIRD_WAKE_PIN` or `WEIRD_WAKE_OTHER` flags, or 0
with `weirdLastError()` set. `vddBelow` takes 2100, 2300, 3000 or 4000 mV and
returns false on error.

The C ABI is `weird_power_sleep`,
`weird_power_deep_sleep(mode, timeout_ms, pin_handle, trigger)` and
`weird_power_vdd_below`.

## Side effects of stop and standby

- **USB.** The console drops its D+ pull-up for the whole call. The host sees
  the device leave, and after wake-up it re-enumerates with the same serial
  number. Output written while asleep is lost, and 1200-baud ROM entry is
  unavailable until the host reconnects. A sketch that deep-sleeps
  continuously makes `flash --initiate` unreliable. Use BOOT at power-up if
  wired, or recover over SWD. weird-hal does not offer USBFS wake (EXTI 28),
  because the console detaches.
  Flush `Serial` before you sleep.
- **Time.** `millis()` and Embassy time do not advance while asleep. Timers
  that fall due during the sleep fire after wake-up.
- **Watchdog.** The IWDG keeps counting. With a watchdog started through
  `watchdog::Instance`, both calls refuse (`Error::Watchdog`, Arduino
  `WEIRD_BUSY`) unless the timer wake, after AWU rounding, is shorter than the
  watchdog timeout. Feed the watchdog right before sleeping.
- **Standby.** WCH's standby example resumes after the WFI with SRAM intact,
  and `standby()` returns the same way as `stop()`. Whether the chip resets
  instead is one of the pending self-test checks. If it does,
  `reset_flags()` reports the cause. weird-hal does not manage the option bytes
  that WCH parts use to select that behavior. Crash records in `.uninit` SRAM
  survive any reset other than a power cycle.
- **USB-PD.** The PHY cannot answer while stopped. A source message then goes
  unacknowledged, and the source's hard reset can briefly remove VBUS. Do not
  deep-sleep while holding a contract. weird-hal does not offer USB-PD wake
  (EXTI 29).
- **Debugging.** QingKe does not sleep while a WCH-Link holds it in debug
  mode.
- **Clock.** The HSI restarts on wake-up. The driver reapplies the configured
  prescaler and flash wait states before returning.

## Status

Everything on this page is build-only. The Arduino probe in
[`ch32-power-selftest`](https://github.com/weirdparts/weirdo/tree/main/docs/internal/development/runtime-probes/ch32-power-selftest)
covers `weird::sleep`, `deepSleep`, `standby` and `vddBelow`. The Rust
[`ch32-clock-selftest`](https://github.com/weirdparts/weirdo/tree/main/docs/internal/development/runtime-probes/ch32-clock-selftest)
covers the AWU against the time driver, peripherals at 48, 24, 16 and 8 MHz,
and stop woken by BOOT. There is no USB suspend support.
