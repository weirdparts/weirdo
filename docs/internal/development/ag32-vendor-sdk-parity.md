# AG32 vendor SDK parity plan

Goal: everything AGM's SDK (`framework-agrv_sdk` and its PlatformIO platform)
lets a program do on the AG32VF303KCU6, `weird-hal-agm` and `weirdo` do too,
measured on the Diretta bench. The SDK has no licence, so behaviour and register
sequences are re-derived and re-measured, never copied.

## Where we are

| Vendor SDK | weird-hal-agm | Status |
|---|---|---|
| uart, spi, i2c (all instances) | `uart`, `spi`, `i2c` | done, bench-verified |
| gptimer | `timer` (PWM, capture, `start_encoder`, `one_pulse`) | done: quadrature encoder counted 12 for three forward cycles and back to 4 after two reverse; one pulse of exactly 500.0 µs. Break and dead-time not offered (no complementary outputs are routed) |
| can | `can` | done, with single acceptance filters (`set_filter`, `set_extended_filter`, `accept_all`), checked in self-test: exact, masked and extended filters passed only matching frames |
| usb device | `usb` (CDC ACM) | done; host/OTG missing |
| dmac | `dma` | memory-to-memory and UART TX done; peripheral-paced RX/SPI in progress |
| crc, watchdog, iwdg, rtc | `crc`, `watchdog`, `iwdg`, `rtc` | done, with backup registers and calibration (kept over a software reset); RTC clock output missing |
| interrupt (PLIC/CLINT) | `irq`, `fabric::Interrupt` | done |
| analog IP (ADC/DAC/comparator) | `fabric` cores | done |
| system: clock source, PLL switch | `fabric::start`, `system::use_pll` | done; PLL lock retried as the SDK does, flash clock divided above 100 MHz |
| system: reset flags, boot mode, software reset, clock source, oscillator setting | `system` | done, bench-verified 2026-12-02 |
| system: MTIME prescaler, debug freeze | `system::set_mtime_prescaler`, `set_debug_freeze`, `keep_debug_in_stop` | done: prescaler divides by value + 1 (0, 1, 9, 99 gave 100,036, 50,018, 10,003, 1,000 ticks per 100,000 cycles); with freeze on, mtime and the RTC did not move across a one-second debugger halt (mtime moved 10.1 M with it off). Peripheral clock gating is left to each driver |
| system: sleep, stop, wake-up lines | `system::sleep`, `stop`, `set_wake` | done; stop woke on the RTC alarm |
| system: standby | none | not offered: never ends, or returns at once (see results) |
| timer (SP804 dual timer) | `countdown` | done, bench-verified |
| gpio (processor GPIO, PL061, interrupts) | `port` with `gpio1` to `gpio3` cores | done for GPIO1–3 (the ports with fabric lanes); bench: outputs, inputs, rising and both-edge interrupts |
| external interrupts EXT_INT0–7 | `extint` core, `irq::EXT_INT0` | done: lanes from vendor oracles, level interrupt and stop wake bench-verified |
| flash: erase/program at run time, unique ID, capacity | `flash` | done, bench-verified (top sector erase, program, refused overwrite, ID `85 40 12`, 256 KiB); option bytes not offered |
| fcb: RC oscillator in the I/O chain | `fcb::IoConfig` | done: read, rewrite, calibration round trip |
| fcb: PLL chain at run time | none | not offered: reading it corrupts the live PLL (see results) |
| crystal-less USB with live RC trim | `pll_input = "oscillator"`, `fcb::OscillatorTrim`, `UsbSerial::frame` | done: PLL from the fabric RC oscillator; the trim stepped 72 to 68 and held +0.23% of 20 MHz (see results) |
| spi flash / PSRAM helpers | none | phase 4 (no part on the bench) |
| mac (Ethernet) | none | phase 4 (Q32 pins exist, no PHY on the bench) |
| usb host / OTG | none | phase 4 |

## Phases

1. **System control** (processor only, no fabric change): `system` module with
   reset cause and clearing, boot mode, software reset, device ID, clock source
   and divider readout, peripheral clock enable/reset, debug-stop bits, SWJ pin
   release, MTIME prescaler, HSI trim (`MISC_CNTL`); `power` with sleep, stop and
   standby plus wake-up edges (`WKP_*`, RTC alarm); SP804 `TIMER0/1`.
   Bench checks: reset flags across power cycle, soft reset and IWDG; HSI trim
   against Saleae-measured UART bit time; stop/standby current and wake on RTC
   alarm; SP804 period on a pin toggle.
2. **Pins and storage**: processor GPIO through fabric GPIO lanes with PL061
   interrupts; EXT_INT lanes; runtime flash erase/program in a reserved top
   sector, option-byte read, flash unique ID.
3. **Clocks at run time**: PLL and RC-oscillator reprogramming over the FCB
   chain (never while SYSCLK is on the PLL, see the bench note on blanking the
   fabric); crystal-less USB using the vendor's start-of-frame RC trim idea.
4. **Parts not on the bench**: SPI flash/PSRAM, MAC, USB host. Implement only
   with hardware to verify.

The fabric side: the vendor router fitted about four times the logic of our
strict flow, because about a quarter of the hops it uses had no codeword in
AGaMEMnon. The vendor's mux connectivity is built in its binary, not shipped as
data, but Supra itself answers which hops exist: its LOAD flow accepts any path
and its bitgen encodes only real hops (`tools/ag32_vendor_oracle.py`). That
confirmed every logic-tile hop we had, matched AGaMEMnon's codewords, and added
61,931 hops, 6,684 of them into the x = 13 column; the toolchain patch now carries
162,743 with the vendor's codewords.
An 8-lane core at 69% of the chip builds and runs, using 1,126 of the
oracle-only hops. Routing is no longer what limits size: 10 lanes synthesizes to
more cells than the chip has slices, where the vendor packs the same logic into
about 75% of ours. The vendor cannot route 12 lanes either. See "Design size" in
the validation note.

Register facts the SDK gave that AGaMEMnon listed as unknown, confirmed here:
GPIO `RIS` 0x414 and `IC` 0x41C (port interrupts), `DBG_CNTL` 0x1C bit 2 (debug
kept alive in standby), wake-up `RISE`/`PENDING` 0x20/0x28 (bit 8 the RTC
alarm), `RTCCR` 0x3C and backup registers from 0x40 (kept over a software
reset), and the PLL chain's one-bit read offset and destructive read.

## Bench results, 2026-12-02 (project `.tools/projects/wsys2`)

- Reset cause after power-up `0x0c000000` (power-on and pin); clearing gives
  0; after `system::reset()` it reads `0x10000000` and the flash program boots.
- `MISC_CNTL[3:0]`, measured in core cycles per 64 LSI ticks with the system
  clock on the internal oscillator: 0–7 all about 16,390 (about 14.6 MHz at the
  board's 57 kHz LSI), 8–15 all about 32,750 (about 29.2 MHz). Only bit 3 does
  anything visible.
- Countdown: 100,000 ticks at prescale 16 took 1,600,022 core cycles; 50,000
  on counter 3 took 50,028. Periodic interrupts every 10,000 ticks: 199 in
  2,000,000 cycles.
- Sleep: 20 wakes for 20 timer interrupts, and `mcycle` advanced only 3,102
  over 1,000,000 bus clocks, so sleep gates the core clock.
- Stop with an RTC alarm 57,000 LSI ticks out: woke after 57,159, wake
  pending bit 8, `mcycle` advanced 40,574, system clock back on the PLL.
- Standby: entered (`PWR_CNTL` 3, debug lost without the debug-standby bit),
  the RTC alarm flag set, but no wake and `WKP_PENDING` stayed 0. Recovered by
  a power cycle.

## Bench results, 2026-12-02 afternoon (project `.tools/projects/wsys3`)

- PLL chain (FCB address 0x401): the vendor's struct decodes only one bit
  later than a read returns (input ÷2, feedback ×75, output 0 ÷30 = 10 MHz,
  `PLL_EN_FLAG` 1 for this image). Each read moves the live chain by one bit,
  and a write does not take: three reads stopped the chip, debugger included,
  until a power cycle. A write with `REG_CTRL` 0 also stopped it. AGM's SDK has
  the read and write functions but never calls them.
- I/O chain (0x400): reads are stable, a write-back is exact, and the RC
  oscillator calibration (7 bits at bytes 52–53, bit-reversed) changes and
  restores. The Diretta runs its PLL from the 8 MHz crystal, so the RC
  oscillator's rate was not measured.
- Standby again: with the RTC alarm interrupt enabled (`CRH.ALRIE`), or with
  the independent watchdog running, `wfi` returned at once (RTC unchanged,
  nothing pending in the PLIC); with neither, the chip never woke. Wake-up line
  settings made no difference.

## Flash at run time (2026-12-02)

The controller ignores control-register writes while locked, including the
raw-command read the SDK uses for the JEDEC and unique IDs, so the driver
unlocks around those too. On the Diretta: manufacturer 0x85, capacity 256 KiB,
a 128-bit unique ID; the top sector (0x8003F000) erased to all ones, took four
words, refused a write over a programmed word, and erased again, with the boot
program at 0x80000000 untouched. Erase and program wait in routines placed in
SRAM (`.data`), so they also work from a flash-booted program.

## External interrupt lines (2026-12-02)

Supra routes EXT_INTk through the south boundary mux `X4Y5_BBMUXS0(k+1)` into
`X0Y5_SinkMUXPseudo(191+k)`. Eight oracle builds (`.tools/agm/work/xint_*`)
witnessed 39 feeder hops into those muxes; their codewords match the
tile-invariant south-boundary rule in 56 of 56 vendor hops, and with one line in
use the vendor idles the other seven at input 8. The patch adds lanes
`MCU_EXT_INT0`..`7`. On the board (project `.tools/projects/wext`, `wext.py`):
line 0 interrupts while IO26 is high (level, about 270,000 calls in 0.3 s),
once on enable from a pending left by the fabric load, and not otherwise while
low; line 1 rising on IO5 ended `system::stop` with wake bit 1.

## Crystal-less USB (2026-12-02, project `.tools/projects/wusbo`)

Vendor oracles (`.tools/agm/work/gv_osc60*`, `PLL_CLKIN PIN_OSC`) differ from the
crystal build in image byte 125 bit 7 (PLL input) and, once `CFG_RCOSC_EN` and
`CFG_RCOSCCAL` are set, byte 61 (the oscillator field of the I/O chain,
bit-reversed: 0x26 is enabled at calibration 72). `PIN_HSI` cannot reach the PLL
(Supra: "Can not route to pin pll_inst|clkin"). The vendor also moves one X21Y5
mux the open flow never sets; it was not needed. The patch sets both bytes when
`AGAMEMNON_Q32_PLL_OSC` gives the calibration.

Core cycles over 64 USB frames (1,280,000 at exactly 20 MHz), by calibration: 64
1,260,755; 68 1,282,857; 72 1,305,733; 76 1,329,555; 80 1,353,721. One step is
about 0.46%. The console UART garbles above about +3%. USB enumerates and echoes
at +2%; `OscillatorTrim` (256-frame window, 0.25% dead band) settled at 68,
1,282,935 cycles (+0.23%).
