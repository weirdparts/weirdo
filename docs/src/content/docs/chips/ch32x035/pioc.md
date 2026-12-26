---
title: "PIOC"
---

Hidden inside the CH32X035 is a second processor. WCH calls it the PIOC, or
the eMCU. It is an 8-bit RISC8B core with its own program and its own two
pins, and it runs at the system clock, 48 MHz on weird-hal boards. Most
instructions take one clock and jumps take two. A PIOC program can toggle a
pin, sample it or wait for an edge with timing you count in clock cycles,
while the main core handles USB and interrupts.

Bit-banged protocols need exactly that. A WS2812 LED strip needs bits timed to
a few hundred nanoseconds. On the main core, one USB interrupt in the wrong
place corrupts a pixel. On the PIOC that cannot happen, because nothing
interrupts the PIOC.

weird-hal gives you:

- `#[pioc::program]`, which compiles PIOC programs written in a subset of
  Rust when your firmware compiles
- an assembler for WCH's WASM53B syntax that runs at compile time (`pioc!`) or
  from the command line (`weirdo pioc asm`)
- a disassembler and a cycle-counting simulator, so you can test programs on
  your computer
- `weird_hal::pioc`, the driver, which loads, starts, stops and resets
  programs and handles the mailbox, shared registers and interrupt-driven
  async waits
- ready-made drivers for WS2812/NeoPixel LEDs, a 1-Wire master, and NEC
  infrared transmit and receive
- [programs to start from](#start-from-a-ready-made-program) for a second serial
  port, a rotary encoder, DHT22 and HX711 sensors, DShot motors and more
- C ABI and Arduino bindings, including a NeoPixel class

:::caution
**Experimental**

The PIOC self-test, which needs no wiring, passed on an LQFP48 part, and the ready-made
programs on a Logica. They have not yet met a real LED strip, 1-Wire device or IR
receiver. See [status](#status).
:::

## How it compares with RP2040 PIO

If you know PIO on the Raspberry Pi RP2040, the PIOC fills the same niche.
The two make different trades:

| | RP2040 PIO | CH32X035 PIOC |
| --- | --- | --- |
| Engines | 2 blocks × 4 state machines | 1 core |
| Program | 32 instructions per block | 2048 16-bit instructions, in 4 KiB of system SRAM |
| Instruction set | 9 I/O-specific instructions, each with side-set and delay | 66 general instructions: ALU, bit operations, calls (6-level stack), table reads, `WAITB` events |
| Timing | 1 instruction per clock, fractional clock divider | 1 per clock (2 for jumps), no divider; delays are loops or timer 0 |
| Pins | Any GPIO, up to 32 per state machine | IO0 (PC18 or PC7) and IO1 (PC19) |
| Host interface | 4-word TX/RX FIFOs per state machine, DMA | 1-byte mailbox each way with handshake flags, 33 shared byte registers, SRAM for bulk data (host writes while the PIOC is stopped) |
| Interrupts | FIFO levels and IRQ flags | `SB_INT_REQ`, set by the program, raises `PIOC_IRQn` |
| Helpers | Autopull/autopush shift registers | 8-bit timer/PWM on IO0; PWM-duty or Manchester bit codec on IO0; level-change wake |
| Tooling here | `pio!` (pio-proc) | `#[pioc::program]` for a Rust subset, `pioc!` with WASM53B syntax, plus simulator |

The PIOC has far fewer pins and no FIFOs. You will not run eight protocols at
once on it. But it is a full processor with room for 2048 instructions. A PIOC
program can parse a protocol, count, branch and check timeouts on its own. On
PIO, that work needs the main core.

## Set up the board

`[pioc]` in the board definition names the pins:

```toml
[pioc]
io0 = "PC7"          # or "PC18"; omit for no IO0
# io1 = "PC19"
# release_swd = true # required for PC18 or PC19
```

| Pin | Signal | Notes |
| --- | --- | --- |
| PC7 | IO0, remapped (AFIO PCFR1 bit 23) | LQFP48 only. Board validation refuses it on QFN28 |
| PC18 | IO0 | SWD SDIO |
| PC19 | IO1 | SWD SDCK |

The section also reserves memory. The PIOC's program lives at 0x2000_4000 to
0x2000_4FFF, so the linker gets 16 KiB of RAM instead of 20 KiB. `Pioc::new`
refuses to run if the linked image reaches that address. weird-hal's PIOC
programs assume a 48 MHz system clock, and `Pioc::new` checks for it.

The generated `board.rs` then provides `board::pioc!(p)`, which returns a
`Pioc` on the configured pins. Arduino keeps the configured pins out of
GPIO.

### Using the SWD pads

PC18 and PC19 are the SWD pads. On Logica V2 they are also L11 and R11 at the
end of the side rows. To use them, set `release_swd = true` and
give the board a USB console with `upload.reset = "usb-cdc-1200"`. The console
keeps the ROM loader reachable for recovery. The driver disables SWD only
while it owns those pads, and restores the previous SWD setting when you drop
the `Pioc`. If firmware holds the pads and fails, recover with the BOOT button
or 1200-baud ROM entry.

## Light a NeoPixel strip

On a custom LQFP48 board with IO0 routed to PC7, connect DIN to PC7 and
share ground. Match the data level to the strip's input requirements.
Logica lacks PC7. Keep its SWD pads available for recovery.

**Rust and Embassy**

Enable weird-hal's `pioc` feature. It defines the `PIOC` interrupt handler.

```rust
use weird_hal::pioc::{Ws2812, smart_leds_trait::{RGB8, SmartLedsWriteAsync}};
let mut strip = Ws2812::new(board::pioc!(p).ok().unwrap()).ok().unwrap();
strip.write([RGB8::new(16, 0, 0); 8]).await?;
```

**Arduino**

```cpp
#include <weird/Pioc.h>

weird::NeoPixel<16> strip;

void setup() {
    strip.begin();           // WEIRD_NOT_SUPPORTED without [pioc]
    strip.setBrightness(32);
    strip.fill(weird::NeoPixel<16>::Color(255, 0, 0));
    strip.show();
}

void loop() {}
```

`weird::NeoPixel<N>` follows Adafruit_NeoPixel: `begin`, `setPixelColor`,
`getPixelColor`, `fill`, `clear`, `setBrightness`, `Color` and `show`.

## Ready-made drivers

| Driver | Pin | Behavior |
| --- | --- | --- |
| `Ws2812` | IO0 | `smart_leds_trait::SmartLedsWrite` and `SmartLedsWriteAsync` for `RGB8`, or raw bytes. Up to 3900 bytes (1300 RGB LEDs). Colors go straight into the PIOC SRAM and the bit codec times every bit. Bits are 56 clocks (1.167 µs, as in WCH's example). A 0 is 14 clocks high (292 ns), a 1 is 42 (875 ns), then 300 µs low |
| `OneWire` | IO0, with an external pull-up | Reset and presence, bits, bytes, `MATCH ROM` and `SKIP ROM`, ROM search through `devices()` or `search_next`, and a strong pull-up after a write for parasite power |
| `NecTx` | IO0 to a transistor and IR LED | NEC and extended-NEC frames and repeat codes; 37.97 kHz carrier from timer 0 |
| `NecRx` | IO0 from an active-low receiver module | Decodes on the PIOC; `receive().await` returns `Command`, `Repeat` or `Invalid` |

The 1-Wire driver has its own API. Common Rust 1-Wire crates such as
`one-wire-bus` bit-bang through embedded-hal 0.2 GPIO pins with host-side
delays. Putting the PIOC behind such a pin would move slot timing back to the
host, so weird-hal provides no adapter.

The programs and their protocol logic (CRC-8, ROM search, NEC framing) live in
`weird_pioc_programs`. `weird_pioc_programs::nec::tx` is the NEC transmitter
rewritten in Rust with `#[pioc::program]`, with the same protocol and timing;
the [PIOC Rust reference](/chips/ch32x035/pioc-language/#an-nec-infrared-transmitter)
walks through it. The sources are in
[`crates/weird-pioc-programs/asm`](https://github.com/weirdparts/weirdo/tree/main/crates/weird-pioc-programs/asm).

## Write your own program

[Writing PIOC programs](/chips/ch32x035/pioc-programs/) covers both ways to
write one: Rust with `#[pioc::program]` and assembly with `pioc!`. It also
covers the mailbox protocol and testing in the simulator. The
[PIOC Rust reference](/chips/ch32x035/pioc-language/) documents the language.
In short:

```rust
use weird_hal::pioc::program;

#[program]
mod echo {
    pub static mut COUNT: u8 = 0;
    fn main() -> ! {
        loop {
            host::serve();
        }
    }
    #[command]
    fn next(number: u8) -> u8 {
        COUNT += 1;
        number + 1
    }
}

let mut pioc = board::pioc!(p).ok().unwrap();
pioc.run(&echo::PROGRAM)?;
let reply = pioc.call(echo::next(41)).await;  // 42
let count = pioc.get(echo::COUNT);            // 1
```

## Driver API

| Call | Purpose |
| --- | --- |
| `Pioc::new(io0, io1)` / `board::pioc!(p)` | Take the PIOC and pins; checks routes, the SRAM reservation and the clock |
| `load`, `run`, `start`, `stop`, `reset` | Load and verify a program; run it, pause it (its SRAM becomes writable) or hold it in reset |
| `write_sram`, `write_sram_bytes`, `read_sram` | Data the program reads with `RDCODE`, such as frame buffers; only while stopped |
| `write_data`, `read_data`, `exchange` | The 32 shared registers `SFR_DATA_REG0..31` and `SFR_DATA_EXCH` |
| `get`, `set` | A `#[pioc::program]` static by its `Shared` handle |
| `call`, `blocking_call(command, clocks)` | A `#[command]` of the program, with its arguments and result. The first is async, the second restarts the program after a timeout |
| `push`, `pop`, `try_push`, `try_pop` | A `Queue` of the program. The first two are async |
| `try_send`, `try_receive` | Nonblocking mailbox (`SFR_CTRL_WR`, `SFR_CTRL_RD`) |
| `send`, `receive`, `transact`, `wait_interrupt` | Async; `receive` sleeps until the PIOC interrupt |
| `blocking_send`, `blocking_receive`, `blocking_transact(cmd, clocks)` | Spinning; the transact timeout restarts the program |

## In an Arduino sketch

Put the program in `src/` next to the sketch and include it with `.pioc.h` at the end of
its name. `src/wave.rs` and `src/wave.asm` both become `wave.pioc.h`. Every build
compiles the program again, and shows mistakes in the program's own file.

```cpp
#include <Arduino.h>
#include "wave.pioc.h"

weird::Pioc pioc;

void setup() {
    pioc.begin();                    // WEIRD_NOT_SUPPORTED without [pioc]
    pioc.run(wave::code);
    pioc.set(wave::HALF_US, 100);
}

void loop() {
    uint16_t periods = pioc.get(wave::PERIODS);
}
```

The header has a namespace with the name of the file. It holds `code`, a handle for each
shared variable to use with `get` and `set`, and the program's public constants. In an
`.asm` program, each label becomes `label_NAME`.

It also has a function for each [command](/chips/ch32x035/pioc-programs/#commands) and a
handle for each [queue](/chips/ch32x035/pioc-programs/#queues):

```cpp
pioc.call(leds::color(255, 80, 0));

int16_t steps = pioc.call(encoder::position());

pioc.push(uart::TX, 'A');
uint8_t byte;
while (pioc.pop(uart::RX, byte)) {
    Serial.write(byte);
}
```

`call` waits at most a second. If the program doesn't answer, the result is 0. To tell that
apart from a real 0, pass a variable for the result and check the status:

```cpp
uint16_t steps;
if (pioc.call(encoder::position(), steps) != WEIRD_OK) {
    Serial.println("The PIOC doesn't answer");
}
```

## Start from a ready-made program

In Weirdo on Logica, run **PIOC: New Program…** from the command palette and choose one:

| Program | What it does | Pins |
| --- | --- | --- |
| Square Wave | Makes a square wave, with a period that the sketch sets | IO0, IO1 |
| LED Strip | Runs a light along WS2812 LEDs, in a color from the sketch | IO0 |
| Serial Port | Sends and receives at 8000 to 115200 baud at the same time, with a queue each way | IO0 sends, IO1 receives |
| Rotary Encoder | Counts every step, also while the sketch is busy | IO0 is A, IO1 is B |
| DHT22 | Reads temperature and humidity. A bare sensor needs a 4.7 kΩ resistor from its data pin to 3.3 V | IO0 |
| HX711 | Reads the amplifier of a load cell | IO0 is the clock, IO1 the data |
| DShot | Drives a brushless motor controller with DShot600, and stops the motor if the sketch hangs | IO0 |

This adds the program to `src/`, and the PIOC to the board file. If you haven't changed the
starter sketch, it also becomes one that uses the program. The program is yours to change.
Select **Simulate** to see it work with its device before you connect anything, and
**Build** to check its timing.

They run in the simulator with every build of Weirdo. They also ran on a Logica, where the
main processor played the part of each device. None has been tested with a real device yet.

## C and Arduino

To get a header you can commit or use in another build system, assemble a program, or
compile a Rust one:

```sh
weirdo pioc asm proto.asm -o proto.h
weirdo pioc asm proto.rs -o proto.h
```

That writes `static const uint16_t PROTO[]` and `PROTO_<LABEL>` defines. For
a `.rs` program, each static becomes `PROTO_<NAME>_REG`, its data register
index. `--format` also takes `rust`, `list` and `bin`, and `--name` sets the
array name. `weirdo pioc disasm file.bin` disassembles a binary. Neither
command needs a project or hardware.

```cpp
#include <weird/Pioc.h>
#include "proto.h"

weird::Pioc pioc;
weird::NeoPixel<16> strip;   // separate PIOC owner; use one at a time

void setup() {
    pioc.begin();            // WEIRD_NOT_SUPPORTED without [pioc]
    pioc.load(PROTO);
    pioc.start();
    auto reply = pioc.transact(41);   // reply.value
}
```

`weird::Pioc` also has `stop`, `reset`, `writeSram`, `writeData`, `readData`,
`send`, `receive` and `status`. `transact(command, timeoutMs)` waits up to
1000 ms by default.

The Arduino binding links only into sketches that call `weird_pioc_*` (the
`pioc` C ABI group; see [flash budget](/chips/ch32x035/flash-budget/)). The C
ABI has `weird_pioc_open`, `load`, `start`, `stop`, `reset`,
`write_sram`, `write_data`, `read_data`, `send`, `receive`, `status` and
`neopixel_show`. Its mailbox calls never block. See
[the FFI README](https://github.com/weirdparts/weirdo/blob/main/crates/weird-hal-ffi/README.md).

## Status

| Area | Status |
| --- | --- |
| Assembler encodings | Host-tested: identical to WCH's WASM53B output for all five PIOC examples (2322 words) |
| `#[pioc::program]` compiler | Host-tested in the simulator: arithmetic against Rust, clock-exact delays, control flow, calls and error messages. The no-wiring hardware probe passed on an LQFP48 part (2026-11-11): `delay_ms(100)` measured 100.02 to 100.05 ms by SysTick round trip, a 9979.2 Hz wave counted as 9980 Hz |
| Simulator and programs | Host-tested: WS2812 waveform, 1-Wire reset, bytes and ROM search against modelled devices, NEC transmit and receive loopback |
| Board configuration, linker reservation | Host-tested |
| Driver, C ABI, Arduino, examples | Build-only on both parts; C and C++ conformance runs on the simulator |
| Ready-made programs, 1-Wire, live changes | Passed on a Logica without wiring (2026-12-26). The main processor played each device |
| Hardware | The no-wiring self-test passed on an LQFP48 part (run 3, 2026-11-11) |

Tests with a WS2812 strip, DS18B20 and IR receiver on PC7 are still pending.

### The self-test

[`ch32-pioc-selftest`](https://github.com/weirdparts/weirdo/tree/main/docs/internal/development/runtime-probes/ch32-pioc-selftest)
needs no wiring. It drives PC7 from the PIOC, reads it back from GPIOC INDR and
checks:

- the mailbox (256 round trips) and the shared registers
- instruction timing (771 clocks per loop unit)
- a 10.02 kHz square wave
- timer 0 PWM (25 %, 2930 Hz) and timer mode (183 Hz)
- `SB_INT_REQ` in `SFR_SYS_CFG` and the PFIC pending bit
- the codec bit period (56 clocks)
- the Arduino NeoPixel class

The probe assumes an unused PC7. Check the pin and adapt the local board
definition before running a similar test on custom hardware.
Each line is `<id> ok|FAIL|info <value>`, followed by `PASSED 0`. Info 33
reports the codec period × 100. Failed checks add a `<id> dump` line with the
host-visible PIOC registers. Each check group restarts the program, so one
failure cannot cascade into the next group.

Run 2 passed every check except the mailbox echo. It passed PC7 drive and
readback, shared registers, instruction timing (3220 µs for 3212 expected),
the 10 kHz square wave, timer 0 PWM and timer mode, `SB_INT_REQ` and the PFIC
pending bit, the 56-clock codec and the NeoPixel class.

The mailbox failures in the first two runs were bugs in the probe. Its echo
loop wrapped from 0xFF to 0x00 and sent 0x01 to 0x0A, which are the program's
commands. Command 6 with REG0 = 0 runs a square wave for 6.5 s. The echoes
after it timed out, and in the first run so did the check groups that
followed. The echo loop now stays in 0x20 to 0xFF, and a simulator test runs
the same sequence.
[Run 3](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/validation/ch32-pioc-selftest-run3-2026-11-11.log)
passed with 30 checks ok. Info 25 and 26 showed that a host write to
`SFR_CTRL_RD` leaves the handshake flags alone. The driver still only reads
that register, as WCH's examples do.

To compare the assembler with WCH's `.BIN` outputs, run:

```sh
WEIRD_PIOC_WCH_EVT=/path/to/EVT/EXAM/PIOC cargo test -p weird-pioc --features std --test wch_listings
```
