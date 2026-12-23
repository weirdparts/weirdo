# Independent PIN21 and system clocks on Diretta RAM

One X13Y4 block on AGRV2KQ32 passed both clock assignments. The A port
reads synchronously and the B port writes 18 bits at a time. The external
clock ran at 6 MHz and the system clock ran at 10 MHz from an 8 MHz crystal.
IO5 can gate PIN21 while the system domain keeps running.

## Using the profile

The [example core](project/fabric/probe.v) instantiates `MCU_BUS_CLOCK` and
uses the `clk` supplied by the CLI for the external input. Start a Diretta
Rust project with the blocking runtime and the SRAM boot method. Copy the
[project files](project) into it and point `WEIRDO_AG32_FABRIC` at the extracted
development package. Use `weirdo build` and `weirdo run --no-monitor` with
the normal Tigard configuration. For the gated version, add
`enable = "IO5"` to the `external_clock` table. The engine advertises
`pin_clock.split18_system_hz = 10000000`. The published 2026.12.10-r2 engine
predates this capability.

| Runtime and target | Scope |
| --- | --- |
| Diretta Q32, blocking Rust, DAP SRAM | Normal CLI built and loaded both plain and IO5-gated external readers. Direct engine builds also passed with the clocks exchanged. |
| Processor bus data, extra clocks, initialization, masks and other sites | Outside this profile. Use autonomous logic and one explicitly placed 512 × 18 RAM. |
| Other runtimes, flash boot and other packages | No qualification from this test. |

## What the analyzer measured

Tigard TX drives PIN21. Hold TX in break through configuration and the
processor startup marker, then release it. A burst of 51,200 bytes of 0x55 at
12 Mbaud supplies 256,000 rising edges. IO5 comes from the Tigard reset line
using the [existing enable setup](../ag32-pin-gate-2026-12-10/tigard-enable-control.cfg).
Logic Pro D4 observes PIN14 at the 3.3 V setting, at 10 MS/s for the pin
reader and 50 MS/s for the continuous system reader.

The writer fills all 512 addresses once. The reader compares each returned
word with a locally generated pattern during the first 512 cycles of each
1,024-cycle frame. A separate marker advances the same count eight times
during cycles 640 through 647. Bit 3 of that count produces 64 data
transitions and one marker per complete passing frame. The verifier checks
the spacing of the transitions as well as their number.

| Probe | D4 observation |
| --- | --- |
| System writes, PIN21 reads, direct engine and CLI, plain and gated | All four traces had 16,250 transitions in 250 frames each. Each disabled reader had zero. |
| One wrong expected bit per word | Only the 250 frame markers remained. |
| Only the memory write clock redirected to the stopped pin | Only the 250 markers remained. The writer registers completed their sequence on the system clock before the burst. |
| PIN21 writes, system reads, plain and gated | 108,164 and 108,160 transitions after the burst. Both traces have at least 1,600 complete passing frames. |
| IO5 low during a write burst | The system reader continued for 1,664 marker transitions with no data transitions. |

Releasing break can write address zero before the ungated burst. The
ungated pre-burst trace is consistent with one match per frame. With IO5
low, the pre-burst and blocked traces contain only the marker. For a
system reader we score the payload **after** the writer stops. Reads
during filling have no asserted value. These tests make no promise about
same-address collisions between clocks, cold-start contents, jitter,
electrical margins or synchronization of arbitrary signals.

## Compiler and replay

The original [placement log](placement-before.log) shows competing register
clocks at X14Y4 and X14Y10. The address inputs now use identity LUTs so the
two register groups can occupy different tiles without adding latency.
The constrained placement order took two attempts for the plain external
reader and one for the gated reader at seed 1. The previous order took 18
and 17 respectively and emitted the same two images.

Synthesis preserves both source clocks until the compiler records port
ownership and classifies the registers. The router represents the common
distribution resources with a single logical clock. The image has separate
physical selector banks. Buffer 0 carries PIN21 and buffer 5 carries the
system clock. The route verifier checks the 34 reader and 10 writer
registers against those selectors. For the negative clock control it
rebuilds the image with only the B selector moved from 5 to 0 and the CRC
updated, then checks its hash against the SRAM load log.

Run `python3 verify.py` here for the retained images, selector fields, CRCs,
captures, startup logs, nine refusal cases and ten restored wbig12 rounds.
Pass the path to a development `ag32-fabric` binary as the first argument
to rebuild the seven projects at their recorded seeds and repeat the
refusals. The [local Apple Silicon archive](archive.sha256) was checked
against [the package regression suite](final-package.log). No release was
published. Two external pins driving separate clocks remain a
[vendor-image result](../ag32-split-ram-clock-2026-12-11/README.md).
