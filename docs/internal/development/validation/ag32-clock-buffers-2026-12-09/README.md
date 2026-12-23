# Physical pin-clock buffers

Five native Q32 counter builds constrain the global buffer to slots 0 through
4. Each finishes with zero errors. Slot 5 cannot route this pin input. The
route witnesses identify GclkDMUX/BufMUX 0..4, and each binary sets exactly the
corresponding CFG_SEAMMUX bit at LogicTile 19,12. Configuration-map offsets
refer to the payload, after the eight-byte file header.

The existing Tigard UART TX wire drives PIN_21. Logic Pro channel 4 observes
PIN_14, the counter's low bit. Each image passed 320 bytes of 0x55 at 115200
baud, with all 1600 expected output transitions, for 8000 total. Captures use
10 MS/s and the 3.3 V logic setting. The SRAM-only loader leaves the processor
on RC. The final restore log records reloading the normal R2 wbig12 image.
No persistent image or runtime source changed.

The source engine represents physical buffer selections independently of logical
clock names and rejects conflicting tile-input assignments. Its selector-bank
encoder clears stale selections. The existing clock writer uses the typed
selection model. The source checks and unchanged golden images are retained
with this record. Final checks passed 122 unit tests, all four unchanged golden
images, 1235 parity tests and release clippy. The six default-ignored tests
include the new real-Yosys probe, which was run explicitly for this record.

The source also has the bounded PIN21/buffer-0 profile described below. General
pin/buffer routing, gated and additional domains, and normal CLI integration
remain in progress. These builds do not qualify other pin/buffer pairs, other
packages, clock jitter or electrical/PVT behavior.

The earlier UART-pin witness used buffer 0. The separate PIN_14 routing oracle
used buffer 3; the original record has been corrected to distinguish them.

## Registered gating witness

A phase register toggles at each rising PIN_21 edge and controls a gate on that
same input clock. With combinational gating, its enable transition during the
high phase creates a counted pulse at every input edge. With falling-edge
registered gating, the counter sees exactly every second edge.

The accepted images differ in one configuration bit before the CRC:
CFG_ENA_REG_MODE[0], payload byte 66170 mask 0x10. The raw-file position is
66178, after the eight-byte header. The registered image has its CRC rebuilt
using the existing CRC-32/BZIP2 algorithm. An initial manual patch retained the
old CRC and was rejected with FCB status 0x40; that failed load is retained.
The corrected image was accepted with FCB status 0x000f0002.

Seven patterns per mode passed, including 0x55, 0xaa, 0x00 and 0xff at 115200
baud, 0x55 at 9600 baud and 1 Mbaud, and idle. Combinational mode counted all
8840 expected transitions; registered mode counted exactly 4420. These are
functional digital checks of the enable-sampling mode on gate 0, not analog
pulse-width or PVT qualification. Other gate mode bits are mapped from the
vendor template but have not received this functional check.

The normal vendor ENA_REG_MODE parameter produced identical binaries. A second
experiment renamed it to CFG_ENA_REG_MODE in the mapped netlist; that also
produced identical binaries. The hardware witness therefore uses the explicit
single-bit mutation, not a claimed successful vendor differential. The source
encoder is checked against the two accepted complete images, including CRC.
The final restore log records returning to normal R2 wbig12 afterward.

## Source-generated pin clock

The complete source flow builds an eight-bit counter with `AG32_PIN_CLKBUF0`.
The internal option `AGRV2K_PIN_CLOCK0=1` selects a separate digest-bound source
catalog. It requires Q32, physical buffer selector 0 and an explicit maximum
input rate in `AGRV2K_PIN_CLOCK_HZ`, capped at 500000. Clocked FFs stay at
LogicTile 19,12. BRAM, core/processor splitting and processor connections are
refused. The [normal source CLI path](../ag32-pin-clock-cli-2026-12-09/README.md)
now passes the same hardware patterns and stopped-clock startup. The released
R2 packages refuse this development request.

All nine pad-to-buffer hops have owned routing resources and complete selector
codewords. The input net must have one physical PIN21 input pad and exactly one
buffer consumer. The source packer locks its root wire and every hop. The
independent routed-JSON validator rejects foreign claims, conflicting aliases,
wrong pads, extra fanout and an incomplete path. Its Hz timing budget is separate
from the processor PLL setting.

An initial image loaded but produced no transitions. The first encoder omitted
`CFG_OMUX15[0]` at RogicTile 21,4, payload byte 73246 mask 0x08. The RRG's empty
configuration label did not mean this hop was fixed. A one-bit comparison with
the passing vendor image isolated the missing enable. Clearing the unrelated
HSE input bit did not help. These diagnostic captures are retained. The final
encoder owns all 81 selector fields, including this enable and zero bits.

The rebuilt, unpatched image is
`0b188d0bf3f2668614575e54230fd819530743ca302dda86bbf0a7f7074c28b3`.
It passes the same seven patterns and rates as the vendor witness, with all
8840 expected transitions and none during idle. The 1 Mbaud alternating pattern
supplies rising clock edges at up to 500 kHz. `source-pin/check-results.py`
rechecks the retained captures and their image identity. The reported 284.38 MHz
Fmax concerns internal counter paths; it does not qualify that external input
rate. The profile remains capped at the measured 500 kHz maximum.

`tests/pin_clock.rs` rebuilds this development probe with real Yosys. Run its
ignored build test explicitly; loading hardware is a separate operation. The
probe uses Yosys 0.71 on this host. Normal R2 wbig12 was restored afterward and
passed another 1000-update parallel-lane round with matching sums and zero CRC.
No persistent image changed.

## Runtime impact

| Board/part and boot mode | Rust | Embassy | Arduino | MicroPython | Weirdo/templates | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| Diretta Q32 SRAM | hardware-passed: diagnostic loader, vendor witnesses and bounded source pin clock | unsupported: no AG32 executor | unsupported: no AG32 core | unsupported: no AG32 VM | R2 restoration passed; bounded source CLI clock path qualified separately | not affected: SRAM only |
| Q32 persistent boot | not affected: no HAL, startup or persistent format change | unsupported | unsupported | unsupported | no new persistent clock configuration | unchanged |
| Other AG32 packages | no new hardware claim | unsupported | unsupported | unsupported | existing package limits retained | not affected |
