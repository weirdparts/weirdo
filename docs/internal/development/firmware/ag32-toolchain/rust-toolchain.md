# AG32 fabric toolchain in Rust

weirdo builds AG32 fabric images with `ag32-fabric`, built from `crates/weird-agrv2k`. It replaces AGaMEMnon's Python netlist passes, device-database emitter, checks and bitstream generation, and nextpnr with its `agrv2k` architecture. Yosys 0.71 is linked into the release (see [README.md](README.md)), so nothing outside `ag32-fabric` runs. The device data (chipdb tables, synthesis scripts, the Q32 tables) is in `crates/weird-agrv2k/data` and ships in the same release; see [README.md](README.md) for releases. No Python runs.

## How it was checked

Each stage was compared with AGaMEMnon on the same input before the next one used it. The corpus is the exact build request weirdo makes for the 43 fabric projects in `.tools/projects`: `top.v`, `board.pcf`, `agamemnon.toml`, arguments and environment.

| Stage | Module | Check |
| --- | --- | --- |
| Synthesis invocation and netlist passes | `front` | byte-identical netlist after every pass, 43 of 43 designs |
| Device database | `emit` | every table byte-identical; `dev_pips.csv` equal as rows (Python's own row order is random for about 220 processor-edge rows) |
| Netlist import and export | `json` | 38 routed netlists read and written back byte-identical |
| Packing and the placement and routing rules of `agrv2k.cc` | `agrv2k` | pack logs line for line the same as nextpnr's |
| Placement | `place` | same placement as nextpnr for the same seed: the arithmetic follows Eigen's and clang's fused multiply-adds, and ties sort as libc++ sorts them |
| Routing | `route` | legal by the same post-route audits and router1 check; deterministic under any load |
| Timing | `timing` | nextpnr's report text |
| Build orchestration | `build` | the same attempt ladder, fallbacks and refusals as `agamemnon build` |
| Bitstream | `bitgen` | byte-identical image and compressed image, 18 of 18 corpus designs and 58 L48 fixtures |

Those comparisons needed AGaMEMnon beside the port. What stays in the repository:

- `tests/parity`: 1,230 tests carried over from 181 of AGaMEMnon's 288 Python test files, each naming the test it comes from. The other files test the Python command line, packaging, programming, qualification campaigns or research tooling, which the port does not have. Porting them found three differences, now fixed: an out-of-range `[fabric] seed` was ignored instead of refused, the ownership trace was not protected like the image, and the end of packing could remove an imported cell named like a generated constant.
- `tests/fabric_builds.rs`: twenty-one designs built by the `ag32-fabric` binary from the committed data, with recorded synthesis standing in for Yosys, must give their recorded images.

Images are the same on every host: placement takes `exp` and `pow` from the `libm` crate rather than the platform's math library, whose last bit differs between macOS and glibc and once changed a placement. The fabric tests give identical images on macOS arm64 and Linux x86-64.

## Clocking autonomous Diretta logic from U0_RX

In a Diretta Rust SRAM project, set the maximum external rate in Hz. Omit
`enable` for continuous clocking. The default gate samples IO5 on falling clock edges.

```toml
[env.prototype.fabric]
external_clock = { pin = "U0_RX", max_hz = 6000000, enable = "IO5" }
lut_adders = true
```

The example above is equivalent to setting `enable_mode = "registered"`
inside `external_clock`. Keep IO5 stable around the falling edge. Changing
IO5 while PIN21 is stopped cannot update the sample.

For a [combinational gate](../../validation/ag32-combinational-gate-2026-12-18/README.md),
use a source engine advertising `pin_clock.combinational_enable_pin = 5`.

```toml
[env.prototype.fabric]
external_clock = { pin = "U0_RX", max_hz = 6000000, enable = "IO5", enable_mode = "combinational" }
```

This produces the logical AND of the two inputs. **Change IO5 only while
PIN21 is low** for full pulses. An IO5 transition during a high phase
can start or truncate a pulse. Keep the resulting clock within the declared
rate. Both modes reserve IO5 and exclude `second`.

For a single external clock, the source CLI and engine
offer [five physical PIN21 buffers](../../validation/ag32-pin-buffers-2026-12-18/README.md).
The default is zero. Select an alternate explicitly inside `external_clock`.

```toml
[env.prototype.fabric]
external_clock = { pin = "U0_RX", max_hz = 6000000, buffer = 4 }
```

Check `ag32-fabric --capabilities` for `pin_clock.single_clock_buffers` before
using buffers 1 through 4. With an IO5 enable, check that the selected
buffer also appears in `pin_clock.gated_buffers`. The source engine supports
[both gate modes on all five buffers](../../validation/ag32-gated-buffers-2026-12-18/README.md).
An engine with IO5 gating but no buffer list supports gating on buffer 0
only. For an independent IO5 clock see [buffer pairs](#using-io5-as-an-independent-clock).

```toml
[env.prototype.fabric]
external_clock = { pin = "U0_RX", max_hz = 6000000, buffer = 4, enable = "IO5", enable_mode = "combinational" }
```

The selected buffer feeds the core's usual `clk` input. The same selection
applies to all PIN21 RAM ports. System-clock ports keep their own buffer.

The [132-tile test](../../validation/ag32-pin-distribution-2026-12-15/README.md)
includes a complete project example. The external rate is a
timing requirement. Supply the clock on the pin. The processor starts from
its own PLL even while the input is stopped. Reserve the clock pin and any
enable pin exclusively for this function. Use autonomous cores without
processor ports.

Up to [four 512 × 18 simple dual-port RAMs](../../validation/ag32-pin-ram-banks-2026-12-17/README.md)
can share this clock. Set `ag32_sdp18` explicitly on each array and give
each a distinct site from `X13Y1_BRAM`, `X13Y2_BRAM`, `X13Y3_BRAM` and
`X13Y4_BRAM`. The optional IO5 enable gates the whole group. Each array
has a full-word writer on B and synchronous reader on A. Reading the
same address on the write edge returns the previous word.
The [split-clock profile](../../validation/ag32-external-ram-sites-2026-12-17/README.md)
below also supports these four sites together.

```verilog
(* ram_style="ag32_sdp18", BEL="X13Y4_BRAM" *) reg [17:0] words [0:511];
always @(posedge clk) begin
    if (write_enable) words[write_address] <= data;
    q <= words[read_address];
end
```

Leave out initial contents and lane masks. Both ports must use the same
clock. Check for the chosen site in `pin_clock.external_ram_sites` in the
engine capabilities. For multiple memories also check that
`pin_clock.max_common_arrays` covers the requested count. If the field is
absent, use one array. Older development engines advertising only
`pin_clock.sdp18_site` support X13Y4 alone.

For [independent RAM clocks](../../validation/ag32-split18-2026-12-15/README.md),
use the same external clock configuration and set the system clock to 10 MHz
with an 8 MHz crystal. In the core, instantiate the system clock directly.
The CLI supplies `clk` from PIN21. The writer below is on the system clock.

```verilog
wire sys;
MCU_BUS_CLOCK system_clock(.CLK(sys));
(* ram_style="ag32_split18", BEL="X13Y4_BRAM" *) reg [17:0] words [0:511];
always @(posedge sys)
    if (write_enable) words[write_address] <= data;
always @(posedge clk)
    q <= words[read_address];
```

You can swap the two clocks. Generate each port's address, write data and
enable in that port's own domain. Consume the read result on the reader's
clock. The compiler checks these paths before and after routing. Keep
same-address reads and writes apart in time. Their result is unspecified
across asynchronous clocks. IO5 stops only the external side. Omit
initialization, masks and processor data ports. Check for
`pin_clock.split18_system_hz = 10000000` in the engine capabilities.

For [multiple split-clock memories](../../validation/ag32-split-ram-banks-2026-12-17/README.md),
check `pin_clock.max_split_arrays` for the supported count. An engine
supporting `ag32_split18` without that field accepts one. Instantiate the
clock source once. Set a distinct BEL on each array, use `ag32_split18`
throughout and connect A and B to different clocks on each array.

If `pin_clock.per_site_clock_order` is true, the clock order can differ
between arrays. For example, a [two-bank round trip](../../../../../crates/weird-agrv2k/tests/fixtures/fabric/mixed-sys-12/top.v)
can write the first array on the system clock, read it on PIN21, and write
the second array on PIN21 for the system clock to read. The same rule
applies with [IO5 as the other clock](../../validation/ag32-mixed-ram-clocks-2026-12-17/README.md).
On older split-clock engines, use the same order for every bank.

### Using IO5 as an independent clock

The [two-input profile](../../validation/ag32-dual-pin-2026-12-16/README.md)
requires the source CLI and an engine advertising `pin_clock.second_pin = 5`.
Keep the 10 MHz system clock and 8 MHz crystal. Reserve both pins and omit
`enable`. Use autonomous custom cores that declare both `clk` and `clk2`.

```toml
[env.prototype.fabric]
external_clock = { pin = "U0_RX", max_hz = 6000000, second = "IO5", second_max_hz = 7500000 }
lut_adders = true
```

With the source engine, choose any [two distinct buffers](../../validation/ag32-dual-buffers-2026-12-19/README.md)
from `pin_clock.independent_clock_buffers`. The default pair is PIN21 on
0 and IO5 on 1. If you set `buffer = 1` and omit `second_buffer`, IO5
moves to 0. Engines without the new capability support only the original
pair when they advertise `second_pin = 5`.

```toml
[env.prototype.fabric]
external_clock = { pin = "U0_RX", max_hz = 6000000, buffer = 3, second = "IO5", second_buffer = 4, second_max_hz = 7500000 }
```

`clk` comes from PIN21 and `clk2` from IO5. The rate in `max_hz` applies
only to PIN21. For [IO5 bursts](../../validation/ag32-io5-rate-2026-12-18/README.md),
choose `second_max_hz` in 1..=7500000 and an engine advertising at least
that rate in `pin_clock.second_max_hz`. Use the fastest rate within a burst,
even if long pauses lower the average. The engine budgets register paths
on each input separately. Omitting this key preserves the stepped profile
with its 10 MHz timing budget. The processor PLL stays at 10 MHz.

Use independent registers on each clock
or replace `sys` in the split RAM example with `clk2` and remove the
`MCU_BUS_CLOCK` instance. Keep the reader stopped until its data is valid.
The two ports may run together on separate address ranges after filling
the read range. The application must prevent same-address collisions.
The compiler rejects register paths between the clocks, including paths
through combinational logic.

### Running three clocks in one core

For [three independent domains](../../validation/ag32-three-clocks-2026-12-19/README.md),
use the two-input configuration above with an engine advertising
`pin_clock.max_clock_domains = 3`. Keep the 8 MHz crystal and 10 MHz system
clock. Instantiate one `MCU_BUS_CLOCK` inside the core. The CLI supplies
`clk` and `clk2` and synthesis discovers the system clock.

```verilog
wire sys;
MCU_BUS_CLOCK system_clock(.CLK(sys));
reg [11:0] t = 0;
reg [3:0] a = 0;
reg [8:0] b = 0;
always @(posedge sys) t <= t + 1'b1;
always @(posedge clk) a <= a + 1'b1;
always @(posedge clk2) b <= b + 1'b1;
assign result = a[3] & b[8] & t[11];
```

This output is for observation only. Asynchronous edges can truncate a
pulse. Keep synchronous logic within its own domain. For data transfers,
give each `ag32_split18` bank two distinct clocks from the three sources.
Generate the address, write enable and write data in the writer's domain
and the read address in the reader's domain. Consume the synchronous
output in the reader's domain. The application must sequence access so
that the reader only sees valid data and the ports never collide. The
compiler adds no synchronizers or handshakes. The tested RAM designs
fill two banks on `sys`, copy into two more on one pin and compare on the
other pin. The system clock stays on buffer 5.

### Selecting a development engine

For the development package, set `WEIRDO_AG32_FABRIC` to the extracted
package directory. Check `ag32-fabric --capabilities` for
`pin_clock.max_hz` and `pin_clock.logic_tiles`. The published
2026.12.10-r2 package supports 500 kHz on one tile.

## Building L48 left-edge outputs

Set `device` to `AGRV2KL48` and use ordinary PCF output assignments such as
`set_io value PIN_25`. Pins 25 through 28 can run separately or together.
The release-strict compiler binds their fixed slice-to-pad routes and checks
the resulting image. The [example requests, Verilog and reference checks](../../validation/ag32-l48-left-outputs-2026-12-14/README.md)
include a four-bit counter and combinational processor-address outputs.

## Building fabric for L64 and L100

Use `ag32-fabric build request.json` with `device` set to `AGRV2KL64` or
`AGRV2KL100`. Leave the top module portless and use the normal processor fabric
primitives for signals such as AHB address bits and readback. Omit the PCF or
supply one without pin assignments for internal logic. For scalar inputs, outputs and bidirectional ports,
assign one PCF pin per port, for example `set_io q0 PIN_33` on L64. The
source engine can route every pin as an input or every pin as an output.
A design can mix fixed directions, tri-state outputs and bidirectional
ports. Each input uses a combinational LUT
before fanout, with no added registers. Ordinary registers can sample
these inputs on `MCU_BUS_CLOCK`. Specify a clock frequency target when
there is an internal clocked path to check.

| Target | Right edge | Top edge | Left edge | Bottom edge | Total |
| --- | --- | --- | --- | --- | ---: |
| AGRV2KL64 | 2, 8–11 | 14–17, 20–31 | 33–47 | 49–59, 61–62 | 49 |
| AGRV2KL100 | 1–5, 7, 15–18 | 23–26, 29–48 | 51–72 | 76–93, 95–98 | 78 |

Check `ag32-fabric --capabilities` on the installed engine. Use
`fixed_inputs` and `fixed_outputs` for the pins available in each direction.
Look for `dynamic_outputs` and `bidirectional` before building with a
runtime enable. Earlier installations may lack these features. The engine
keeps `top_outputs` and `large_left_outputs` for compatibility.

For example, this L64 design drives pin 56 when `e` is high and releases it
when `e` is low. Pin 29 always reports the inverse of the sampled pad level
through combinational logic. The high-impedance state needs an external
source or bias for a defined readback.

```verilog
module top(inout wire q56, input wire d, input wire e, output wire r);
    assign q56 = e ? d : 1'bz;
    assign r = ~q56;
endmodule
```

```text
set_io q56 PIN_56
set_io d PIN_30
set_io e PIN_31
set_io r PIN_29
```

Declare the pad as `output wire` when no readback is needed. To pull low
or release the pad, use `assign q56 = e ? 1'b0 : 1'bz;` for the drive
assignment. The compiler inserts combinational buffers where routing
needs them. This adds no registers.

See the [full package builds and reference checks](../../validation/ag32-output-ring-2026-12-14/README.md)
and the [mixed counter and combinational projects](../../validation/ag32-mixed-outputs-2026-12-14/README.md).
The [input builds and vendor comparisons](../../validation/ag32-input-ring-2026-12-14/README.md)
cover fixed input routes inferred from vendor controls. The
[enable and readback tests](../../validation/ag32-package-enables-2026-12-14/README.md)
exercise both shared and independent control signals. Pin clocks and
electrical qualification on these packages remain open. The Diretta firmware board target is Q32.

The [worked builds](../../validation/ag32-pad-free-packages-2026-12-13/README.md)
include complete RTL and requests for combinational logic, a 10 MHz counter
and separate 10 MHz processor and 20 MHz core clocks. The [top-edge output
projects](../../validation/ag32-top-bank-2026-12-14/README.md) include
the PCFs, expected frequencies and measurements on the shared die pads.

## What differs from AGaMEMnon

The router does not copy nextpnr's: on dense designs nextpnr's router2 kept routed nets that blocked others, so a conflict moved one wire per iteration and took hundreds to thousands of iterations. Once fewer than 300 wires are overused, the router reroutes every arc through a tile holding one, and fully reroutes a small net that has sat on the same overused wire for eight iterations; timing-critical arcs stay. If the result then misses a clock or the processor-lane check, it routes once more without that endgame. A placement whose overuse does not improve for 200 iterations is given up with the overused wires named, so the next seed starts instead of the build waiting out its time limit. Routes are bound per thread only when a net's box and existing route lie inside the thread's quadrant, which makes routing independent of thread timing.

The build runs seeds in a rolling pool instead of waiting for each whole wave.
HeAP can try three additional placements per seed when timing or routing fails;
alternating variants spread cells more thinly. A working placement timing check
stops attempts before routing if they already miss the clock target. Tile
compaction scores only the nets affected by a move, preserving the reference
moves while avoiding repeated full-design scans.

If a native region-constrained placement cannot legalise, the next variant
reduces the processor-fed cone depth from eight to four, two and one. Explicit
cone depths are preserved, and every candidate still has to pass the same
routing, timing and bitstream checks. This lets the 98%-full `wbig10` fit without
changing its RTL. The [placement validation record](../../validation/ag32-placement-2026-12-08/README.md)
contains the frozen inputs, paired measurements, image hashes and board checks.

The device database is emitted on first use into `~/.cache/weird-agrv2k/devdb` (about 3 s; the eight most recently used are kept), keyed by the data, the option context and the engine executable.

## Current placement results

A clean paired run of all 45 frozen designs compared `2db5945` with `7331728`,
using the same sources, device data and Yosys. Only one engine ran at a time,
with at most four seeds in parallel. The order alternated between designs. These
are single paired observations on an Apple M4; small differences are noise, and
a different first winning seed can change the reported maximum frequency.

| Design | Baseline | Current |
| --- | ---: | ---: |
| `wbig10`, 98% of slices | does not place | 251.8 s |
| `wbig10n`, dense 10 lanes | 583.4 s | 353.5 s |
| `wbig8` | 27.9 s | 15.4 s |
| `wbig6s`, dense six lanes | 11.4 s | 11.8 s |
| `wsplit`, 200/100 MHz | 7.3 s | 6.7 s |
| `wcp`, 200/50 MHz | 8.9 s | 8.9 s |
| `wbus`, 100 MHz | 6.4 s | 6.4 s |
| `wlm`, rejected at 100 MHz | 120.4 s | 107.9 s |

43 of 45 build, up from 42. `wbig12` still runs out of slice sites, and `wlm`
still misses 100 MHz. The selected `wbig10` and `wbig8` images are the only ones
that used cone narrowing; both passed ten rounds on the board. The four golden
images remain unchanged. All 1,230 parity tests, the engine unit tests and clippy
pass. The independent `wbig10n` check passed five of eight seeds; three still
stalled in routing. The current engine also rebuilt a 248 MHz PWM image whose period and high
time were checked on the logic analyzer.

The [validation record](../../validation/ag32-placement-2026-12-08/README.md)
has all paired times, clock reports, winning seeds, image hashes, frozen inputs
and the independent seed check. These changes need the source engine; they are
newer than the 2026.12.07 release.

## Earlier release comparison

Build time from Verilog to image with the released `ag32-fabric` (Yosys linked in), four seeds in parallel, the first image wins, on an M-series MacBook with the device database already cached. A first build adds about 2 s to emit it.

| Design | AGaMEMnon | Rust | AGM Supra |
| --- | --- | --- | --- |
| 8 lanes (`wbig8n`) | 155 s | 28 s | 35 s |
| 200/100 MHz split clock stress (`wsplit`) | 312 s | 5 s | |
| 200/50 MHz copier (`wcp`) | 38 s | 7 s | |
| 100 MHz bus stress (`wbus`) | 31 s | 5 s | |
| 48 MHz copier (`wcp1`) | 21 s | 7 s | |

That release built 42 of the 45 corpus designs. It rejected `wbig10` and `wbig12` at placement and `wlm` at its 100 MHz target. The placement fallback above now builds `wbig10`; its earlier failure was caused by the processor region, not total device capacity. `wbig8` and `wbig10n`, which AGaMEMnon never finished, also build.

On the board, images built this way pass: the 8-lane core 10 of 10 rounds with no errors, both copiers (6,000 copies, no errors), the split-clock stress at 200 MHz and the bus stress at 100 MHz with no errors. The peripheral tests (UART1–4, I2C, SPI, GPIO ports, external interrupts, timers and PWM, the quadrature encoder, CAN, UART and SPI DMA, console GPIO) give the same results as with AGaMEMnon's images; only free-running interrupt and cycle counts differ.
