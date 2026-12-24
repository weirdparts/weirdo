---
title: "AG32 clocks and timing"
---

New [Diretta](/hal/diretta/) projects start at 20 MHz. If you
[remove the USB circuit](/hal/ag32/#usb-serial), the default drops to 10 MHz.
Change it when a peripheral needs a specific rate or when you know how
fast your circuit has to run. Check the timing report after each change.

## Clock

The processor, its peripherals and the fabric run from one PLL clock. `clock_mhz`
sets it, up to 248 MHz:

```toml
[env.prototype.fabric]
clock_mhz = 100
```

Embassy projects need 20 MHz and `usb0`.

If you choose a clock that conflicts with USB, remove the `usb0` section.
While that program runs, use [manual recovery](/hal/diretta-usb/#if-weirdo-cant-find-the-board)
to upload another program.

The rate must be one the PLL makes exactly from the 8 MHz crystal: a whole number
of MHz, from 3 to 248, whose multiple by 2 to 128 is a multiple of 4 MHz between
300 and 1024 MHz. Rates of 13, 45, 101, 177, 199, 220 and 248 MHz were measured on
the board. With
`usb0` the rate must also divide 300 MHz and be at least 20, such as 25, 30, 50,
60, 100 or 150. The router checks every path of the fabric against the rate, and
the build fails if a design cannot meet it.

The timing model uses the vendor's worst-case corner (slow silicon, high
temperature, low supply), as AGM Supra does, so a design usually runs well above
the rate it times at: a counter that timed at 158 MHz ran exact at 248 MHz on the
board. `allow_timing_failure = true` builds the image anyway and reports the miss
as a warning, as Supra does; check such an image on the board. Each image's
`build.log` has its critical paths.

Cores the processor reaches over its bus (any core with registers, or with `master
= true`) limit the clock to 200 MHz. Above 25 MHz each access takes three extra
clocks. The router also checks the paths between the fabric and the processor's bus
lanes against `clock_mhz`, and the build reports them as `clk (processor lanes)`.

`core_mhz` runs the fabric cores on a second clock while the processor and the
bus run at `clock_mhz`. It is either `clock_mhz` divided by a whole number, or a
faster rate when one PLL oscillator makes both (not with `usb0`):

```toml
[env.prototype.fabric]
clock_mhz = 200
core_mhz = 100
```

A `pwm` core counts at the cores' clock. With `clock_mhz = 124`, `core_mhz =
248` and `allow_timing_failure = true` it ran exact periods from 10 to 100,000
ticks on the board, and the same image stayed exact with the PLL raised to 272
MHz. The timing model, at the vendor's worst case, gives it about 220 MHz, which
is why the build needs `allow_timing_failure`; when timing is allowed to miss,
the build tries every placement seed and keeps the one closest to its target.

The cores' registers take a second global clock line from the PLL. Bus requests
and the master port cross between the two clocks through handshakes, so an access
takes about 28 processor clocks. The router checks the cores against `core_mhz`
and the bus logic against `clock_mhz`. Cores need no changes, and `master = true`
cores work. `board::CORE_CLOCK_HZ` is the cores' clock and `board::FABRIC_CLOCK_HZ`
the processor's; the PWM and ADC drivers use the first.

## External pin clock

The Diretta toolchain accepts a bounded external clock on U0_RX, physical PIN21:

```toml
[env.prototype.fabric]
external_clock = { pin = "U0_RX", max_hz = 500000 }
```

Add `enable = "IO5"` inside the inline table for a falling-edge-registered
enable. Keep enable stable around the falling edge. Asserting it while the
clock is stopped high does not produce an edge or sample the new enable.

This profile supports autonomous ordinary flip-flops placed at X19Y12 through
clock buffer 0, at up to 500 kHz. The compiler rejects processor-connected
cores, BRAM, other external clock routes and additional domains. The processor
keeps its 10 MHz PLL clock and can initialize while the external clock is
stopped. U0_RX and optional IO5 are reserved for this profile; they cannot also
be core data pins. It only works in Rust programs that run from RAM. Use `weirdo run`,
or **Run…** in the browser.

Remove the `usb` core first, because it needs the PLL. The board then disconnects from USB while the
program runs. Double-tap **RESET** to upload again, or press it once for the saved program.

## Timing constraints

`[fabric.timing]` tells the router what it may relax and what it must add:

```toml
[env.prototype.fabric.timing]
multicycle = { dim = 2 }          # the dim core's registers take up to 2 clocks
false_paths = ["sync"]            # the sync core's registers are not timed
input_delay_ns = { IO26 = 4.0 }   # IO26 changes 4 ns after the clock edge
output_delay_ns = { IO7 = 2.5 }   # IO7 must settle 2.5 ns before the next edge
```

`multicycle` and `false_paths` name cores and apply to every path into their
registers. For an exception between two cores, name the launch and capture cores:

```toml
[[env.prototype.fabric.timing.paths]]
from = "dim"
to = "la"
multicycle = 2
```

Use exactly one of `multicycle` or `false_path = true` per pair. A source-specific
multicycle rule requires a shared clock at one physical rate and preserves existing destination-wide
exceptions. A false path excludes setup and hold only for the named launch and
capture groups. Other launches into the same register remain timed. The build
log reports how many launch/capture groups matched.

Pin delays name board pins used by a core and count from the clock at the
fabric's registers; the pad's own delay is added. Maximum frequency uses physical
path delay and the allowed capture cycles, so changing only the requested target
does not change that limit. When `core_mhz` differs from the processor clock, the report selects the
physical domain with the worst ratio of achievable frequency to target and
prints that domain's actual Fmax and target. Critical path segments include timing credits.

## Large designs

weirdo places the fabric with four seeds at once and keeps the first that routes;
if none does, it tries four more.
Each place-and-route attempt gets 120 seconds. A core of about 1,100 slices needed
nearly ten minutes for the router to finish, so give big designs more time:

```toml
[env.prototype.fabric]
route_seconds = 600
```

`dense = true` builds the same logic in about a quarter fewer slices: registers use
the tiles' own clock-enable lines, the logic is mapped more tightly and adders
use the carry chain in short segments. An 8-lane bus core of about 1,400 slices
builds this way in under half an hour, given an hour for the router:

```toml
[env.prototype.fabric]
dense = true
route_seconds = 3600
```

A design that fills over three quarters of the chip may route only with its adders
built from LUTs. `lut_adders = true` does that, at the cost of a few percent more
slices. A 10-lane bus core of about 1,750 slices (83%) routes this way:

```toml
[env.prototype.fabric]
dense = true
lut_adders = true
route_seconds = 3600
```
