# CH32X035 clock and low-power self-tests

Two no-wiring probes for the ch32-pico. Neither needs a current meter; they
check timing, wake sources and clock-derived peripheral rates.

- `ch32-power-selftest` (this directory, Arduino): `weird::sleep`,
  `weird::deepSleep`, `weird::standby` and `weird::vddBelow` through the C ABI.
- [`ch32-clock-selftest`](../ch32-clock-selftest/) (Rust): the AWU against the
  time driver, peripherals at 48, 24, 16 and 8 MHz, and stop woken by BOOT.

Result lines are `<id> ok|FAIL|info <value>`, then `PASSED 0` or `FAILED <n>`.
Deep sleeps detach USB, so the port disappears until the chip wakes and the
host re-enumerates it. Results wait in `.uninit` SRAM; send `r` after the port
returns. The reset-check tool times the disconnect and the reopen:

```sh
cargo build --manifest-path docs/internal/development/loader/Cargo.toml --bin weird-ch32-reset-check
T=docs/internal/development/loader/target/debug/weird-ch32-reset-check
PORT=/dev/cu.usbmodemSERIAL
```

## Arduino probe

```sh
cd docs/internal/development/runtime-probes/ch32-power-selftest
weirdo sync && WEIRDO_SDK=$REPO weirdo build
weirdo --port $PORT flash --initiate
```

| Step | Command | Expect |
| --- | --- | --- |
| PVD | `$T $PORT read:1 send:v read:1` | 1–3 ok: VDD (3.3 V) is above 3.0 V and below 4.0 V; 3300 is refused |
| Refusals | `send:e read:1` | 10–14 ok: no timer or pin, output pin, `LOW`, PC6 when not opened, and EXTI line 1 held by PB1 |
| Light sleep | `send:z read:0.5 send:x read:1` | 30, 31, 33 ok; 32 is the number of WFI wake-ups before `x` arrived, 33 refuses sleep with interrupts masked |
| Stop 1 s | `send:a reset:5 read:1 send:r read:1` | reopened about 1 s plus enumeration after the disconnect; 20–22 ok (22: `millis()` advanced under 100 ms) |
| Stop 5 s, 12 s | `send:b reset:8 …`, `send:c reset:15 …` | as above; 23–25, 26–28 ok |
| Pin armed | `send:p reset:5 read:1 send:r read:1` | 40, 41 ok: PA0 armed but idle, the 2 s timer woke the chip |
| Standby | `send:s reset:5 read:1 send:r read:1` | 50 ok, 52 `info 1`: standby resumed with SRAM. 52 `FAIL` with 53 = reset flags means standby reset the chip instead; record both |
| Watchdog | `send:g reset:5 read:1 send:r read:1` | 60–63 ok: 5 s and 3.1 s sleeps refused under a 3 s watchdog, 1 s allowed. The watchdog then runs until reset |

`f` prints this boot's reset flags (bit 26 pin, 27 power-on, 28 software, 29
IWDG, 31 low-power). A `FAIL` with ID 29, 32, 35, 49 or 69 at boot means the
chip reset during that sleep; its value is the reset flags.

## Rust probe

```sh
cd docs/internal/development/runtime-probes/ch32-clock-selftest
weirdo sync && WEIRDO_SDK=$REPO weirdo build
weirdo --port $PORT flash --initiate
```

1. AWU calibration at 48 MHz: `$T $PORT read:1 send:w read:25`. Rows 4/7/10
   are nominal AWU periods (µs), 5/8/11 enable-to-first-event, 6/9/12 the
   event-to-event period. Both clocks come from the HSI, so 6, 9 and 12 should
   be within 0.5 %. A shared offset means the AWU clock is not HSI/1024; a 0
   means the AWU did not repeat.
2. Clock runs: for `4` (48 MHz baseline), `8`, `1` and `2`:
   `$T $PORT send:8 reset:5 read:1 send:r read:1`. The port disappears for
   about 12 s while the chip runs at that clock without USB. Ask the user to
   watch the red LED: five blinks, one per second (a stopwatch over the five
   blinks should read about 5 s). Then the chip resets back to 48 MHz.

   | ID | Meaning |
   | --- | --- |
   | 1 | HCLK reported by `rcc::clocks()` |
   | 2, 3 | HPRE register value, flash wait states |
   | 4–6 | AWU 1.3 s: nominal, first event, period (ok within 0.5 %) |
   | 10, 11 | TIM3 PWM on PB4: rising edges in 100 ms (100 ± 2), set frequency |
   | 20, 21 | SPI1 rate for a 250 kHz request; 64-byte transfer time |
   | 30 | USART1 on PB10: 32 frames at 115200 baud (2778 µs ± 5 %) |
   | 35, 36 | ADC VBUS sense mean; time for 64 conversions (µs) |
   | 40–42 | Stop 1 s: woke by timer; HPRE unchanged afterwards; `Instant` advance (µs) |
   | 50 | Time-driver length of the five blinks (5 000 000 µs) |

   Compare 36 between runs. If it grows about sixfold at 8 MHz, the ADC clock
   follows HCLK and drops below the datasheet's 3 MHz minimum there; if it
   stays near the 48 MHz value, the ADC clock is the undivided SYSCLK.
3. BOOT wake: `$T $PORT send:b reset:5 read:1 send:r read:1`, and ask the user
   to tap BOOT a few seconds after the port disappears (do not hold it while
   pressing RESET). 60 ok means the PC17 edge woke stop; 60 `FAIL` with value
   `0x8000000` (134217728) means only the 12 s timer did. While asleep, the
   pressed button pulls D+ high, so the host may briefly log a device that
   does not answer.

## Impact

| Board/part and boot mode | Rust | Embassy | Arduino | MicroPython | Weirdo/templates | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| ch32-pico (C8T6), internal flash, 48 MHz | power API build-only; pending: steps above | build-only (`check-ch32.sh` 24 MHz standby app) | `weird::sleep/deepSleep/standby/vddBelow` build-only; pending: steps above | unsupported: does not fit | templates unchanged (48 MHz, USB) | BOOT + RESET unaffected; 1200-baud entry unavailable while asleep |
| G8U6 custom board, 8 MHz, UART console | build-only (`check-ch32.sh`) | build-only | unavailable: Arduino needs the USB console, which needs 48 MHz | unsupported | `board check` refuses 12 MHz, 32 MHz, USB below 48 MHz and USB-PD at 16 MHz | SWD and manual ISP unchanged |
