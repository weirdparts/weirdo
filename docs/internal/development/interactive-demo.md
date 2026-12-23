# Interactive demo

The interactive demo combines PSRAM, the RGB display, GT911 multitouch and
Embassy timers in one Rust application. It tracks up to five fingers at once on
the [Guition JC4827Q343](../../../boards/guition-jc4827q343/README.md).

## Run it

1. Install `weirdo`. See [Install weirdo](https://docs.weirdware.net/start/install/).

2. Close any serial monitor and remove any recovery SD card.

3. Hold BOOT, tap RESET, keep BOOT held for two seconds, then release it.

4. Run the demo from RAM for two minutes:

   ```sh
   weirdo --board guition-jc4827q343 run --example interactive --initiate --seconds 120
   ```

The installed CLI carries the example source, so this works outside a
checkout. In a checkout, run `weirdo run --initiate` from `examples/d121/`. Its
`weird.toml` defines two environments. `q343` runs from SRAM. `q343-flash`
boots from flash at 396 MHz.

`run` checks every uploaded byte before it starts the image, and it never
writes flash. RESET starts the image in flash again. To install the demo
persistently, enter download mode and run this from `examples/d121/`:

```sh
weirdo --env q343-flash flash --initiate
```

The persistent image keeps the software BOOT recovery path. See
[Flash and recovery](https://docs.weirdware.net/chips/d121/flash-and-recovery/).

## What you see

The screen starts blue. Each finger, up to five, draws a 25 x 25 square.
Tracking IDs 0 to 4 are yellow, cyan, magenta, green and red. Other valid
four-bit IDs cycle through the same colors. The color follows the tracking ID
even if the controller reorders its reports. A square disappears when its
finger lifts. At the edges, the demo clips squares without moving their
centers.

Try two to five fingers, move them together and across each other, then lift
them one at a time. The remaining squares stay visible, with no trails and no
holes where squares overlap. With every finger lifted, the screen is plain blue
again.

The firmware rejects invalid contact counts, duplicate or out-of-range IDs, and
coordinates outside 480 x 272. It requires the GT911's stored dimensions to
match the panel, and it reads the controller's existing configuration without
rewriting it.

## Read the status lines

The terminal shows one line about once a second:

```text
UI status frames heartbeat touches releases contact
```

`UI` is followed by six eight-digit hexadecimal fields.

| Field | Meaning |
| --- | --- |
| `status` | 0 during startup, 1 after the first interactive frame, larger values for a failure |
| `frames` | Completed presentations |
| `heartbeat` | Status task ticks |
| `touches` | Individual contacts seen in fresh reports |
| `releases` | Tracking IDs that disappeared from a report |
| `contact` | Bits 0 to 7 count active contacts. Bits 8 to 15 hold the most contacts at once since boot. Bits 16 to 31 are a mask of active tracking IDs |

For example, `001f0505` in the `contact` field means five contacts with IDs 0
to 4. `00000500` means all fingers lifted after five were seen at once. The
cooperative tasks sample all fields together. GPIO and timer interrupts do not
change these counters.

### Failures

A status above 1 turns the backlight off. The demo keeps the display and touch
devices owned, and the status task keeps reporting.

| Status | Failure |
| --- | --- |
| 3 | The GT911's stored dimensions differ from the panel |
| 4 | GT911 initialization, product ID or I2C |
| 5 | Framebuffer layout |
| 6 | Invalid contact count, ID, duplicate ID or coordinate |
| 7 | GT911 polling |
| 8 | Back buffer unavailable |
| 9 | Presentation submission |
| 10 | Async presentation wait |

Startup can also print a line and halt before the status task starts:

- `PSRAM FAIL` followed by eight hexadecimal digits. A transfer failure reports
  the raw XSPI interrupt status. `ffffffff` means another initialization
  error. Use the PSRAM diagnostic for details.
- `I2C INIT FAIL` when the demo cannot configure the touch bus.
- `SCANOUT INIT FAIL` when the display driver rejects its configuration.

GT911 initialization runs in the UI task after PSRAM setup, so a touch failure
shows up as status 4 rather than a startup line. The driver keeps the typed
error. Use the touch diagnostic for detail.

## How it is built

The [application](https://github.com/weirdparts/weirdo/blob/main/examples/d121/src/bin/interactive.rs)
uses:

- `board::display` for the panel timing, RGB pins and backlight.
- `board::touch` for the I2C1 pins and the GT911 reset sequence.
- [`weird-gt911`](https://github.com/weirdparts/weirdo/tree/main/crates/weird-gt911)
  for initialization and fixed 40-byte report reads over `embedded-hal` I2C.
- `Rgb565Framebuffer` and `DrawTarget::fill_solid` for drawing.
- `Scanout::wait_present(&mut Delay)` for async presentation.

The async entry point builds the devices, starts the status task and awaits
the UI loop. [Device setup](https://github.com/weirdparts/weirdo/blob/main/examples/d121/src/interactive.rs)
initializes the board and turns driver failures into named application errors.
[`Scene`](https://github.com/weirdparts/weirdo/blob/main/examples/d121/src/multitouch/mod.rs)
keeps the contact history for each framebuffer.
[Telemetry](https://github.com/weirdparts/weirdo/blob/main/examples/d121/src/multitouch/telemetry.rs)
holds the counters and the serial encoding. These helpers belong to the
example. Your application can use the drivers directly.

One Embassy task owns touch and display. Each round it polls a complete
contact report, erases every old marker, draws every current marker, awaits
presentation and sleeps for 10 ms. Each physical buffer has its own previous
contact set. Because the task erases all old squares before it draws new
ones, overlapping markers stay intact. After the first blue fills, each frame
updates at most ten rectangles. The HAL withholds CPU access to the buffers
while a presentation is pending.

The reader uses a fixed report buffer and validates contact IDs and
coordinates. A not-ready report keeps the last contacts. A ready report with
zero contacts clears them. The reader does not acknowledge failed reads.

A second task wakes on a 10 ms ticker and sends status every 100 ticks. It
takes one snapshot and sends its 59 bytes with interrupt-driven async UART
writes. At 115200 baud that takes about 5 ms, and the task yields whenever the
UART cannot accept a byte. I2C calls and drawing are synchronous.
Presentation, UART and timer waits yield to the executor. The combined demo
has no UART echo. The internal Embassy panel diagnostic covers async UART echo
and display cancellation.

PSRAM training and one full-capacity clear run synchronously during setup,
before `main` first awaits. The demo leaves the exhaustive memory test to the
PSRAM diagnostic. The image keeps a 4 KiB stack and needs no allocator.

This demo does not use gestures, async I2C or display interrupts. The marker
renderer is an example. It is not a general UI framework, and other boards do
not need it.

## The same demo in other runtimes

Arduino and MicroPython versions draw the same markers through the
Rust-owned display and touch devices. See
[`examples/arduino/multitouch`](../../../examples/arduino/multitouch/README.md) and
[`examples/micropython/multitouch`](../../../examples/micropython/multitouch/README.md).

The desktop simulator tests run the same renderer and telemetry code as the
firmware, without hardware. See [graphics simulator](https://docs.weirdware.net/examples/#graphics-simulator).

## Status

An earlier single-contact version passed on a D121BAV JC4827Q343. The owner
confirmed that the marker followed their finger into the corners and left no
trails. The five-contact version, installed persistently, reported a peak of
five simultaneous contacts and kept presenting frames after release with no
error. Desktop pixel comparisons cover overlap and trail behavior with several
fingers. No separate visual check covers them. The Arduino and MicroPython
ports build and package for the board. See their records for hardware results.

Records:
[interactive demo](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/validation/jc4827q343-interactive-2026-10-27.md),
[multitouch](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/validation/jc4827q343-multitouch-2026-10-27.md),
[multitouch in every runtime](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/validation/multitouch-runtimes-2026-10-28.md),
[Embassy panel diagnostic](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/firmware/d121/README.md#embassy-panel-demo).
