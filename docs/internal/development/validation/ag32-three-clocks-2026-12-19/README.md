# Three independent clocks on Diretta v0

The Q32 source engine accepts PIN21, IO5 and the 10 MHz system clock in
one autonomous core. Use an 8 MHz crystal, the [two-input CLI configuration](../../firmware/ag32-toolchain/rust-toolchain.md#running-three-clocks-in-one-core)
and an engine advertising `pin_clock.max_clock_domains = 3`. One
`MCU_BUS_CLOCK` instance supplies the third clock. No new project key is
needed. The previous two-input engine rejected this design.

Each register retains its original clock through packing and placement.
A logic tile may use one clock. Each split x18 RAM has two ports with
distinct clocks. The compiler records the site and ordered pair for each
RAM and checks them again after routing. It tracks register outputs and
RAM read data through LUTs and rejects paths into another domain. A
combinational output may expose multiple clocks for observation. It can
produce short pulses and must not drive a clock or synchronous input.

## Board measurements

The final two digits identify the PIN21 and IO5 buffers in that order.
Buffer 5 supplies the system clock. All nine images ran from SRAM. The
CLI column identifies the five normal `weirdo build` and `weirdo run`
loads. The other four used the same application with direct DAP loading.

| Probe | Direct | CLI | Logic Pro D4 observations per load |
| --- | --- | --- | --- |
| Sequential bursts | counter10 | counter43 | 51,200 PIN21 and 65,536 IO5 transitions plus 40 or 41 system transitions |
| Overlapping clocks | | overlap20 | 5,296 transitions across 66 system windows |
| System → PIN21 → IO5 | forward34 | forward10 | 16,640 transitions over 256 frames |
| System → IO5 → PIN21 | reverse01 | reverse34 | 16,250 transitions over 250 frames |
| Incorrect comparison bit | negative34 | negative10 | 256 markers only |

The counter XORs the PIN21 divide-by-four output, an IO5 toggle and bit
19 of a free-running system counter. The two observed system half-periods
were 52.427695 and 52.427692 ms. The [verifier](verify.py) fits those
edges, removes one within 8 ns of each predicted transition and checks the
remaining bursts separately. Each IO5 burst had 255 extended intervals.
The 7.5 MHz rate applies inside bursts. Host pauses remain visible.

The overlap probe instead ANDs bit 3 of the PIN21 counter, bit 8 of the
IO5 counter and bit 11 of the system counter. Both external sources ran
during the capture. System windows last up to 204.8 µs and recur every
409.6 µs while stimulated. IO5 keeps the output low for about 34.1 µs
between trains. Inside 170 trains of at least 24 transitions, the PIN21
half-periods measured 1,332 or 1,336 ns. Window boundaries can truncate
the first and last pulse. The verifier allows a host pause to skip windows.

Each RAM probe fills X13Y1 and X13Y3 from the system clock. After fill,
one external clock copies and transforms 512 words per bank into X13Y2
and X13Y4. Only then does the other external clock compare both 18-bit
results on each of 512 addresses. Eight marker increments follow each
scan. Bit 3 of the pass counter therefore changes 65 times per frame.
Changing one bit in the second bank's expected pattern prevents all data
increments while preserving one marker transition. These tests do not
establish asynchronous collision behavior, continuous IO5 timing or
operation on other packages.

## Buffer coverage

The packaged engine also compiled the three-clock counter at seed 1 with
[all 20 ordered pairs](pairs.zip) of distinct external buffers 0 through
4. These are compiler checks. The hardware subset is listed above. The
verifier checks the CRC, both input routes, clock controls, the two
external register tiles and both system tiles in every image. To rebuild
this matrix too, add `--pairs` after the engine path.

## Comparison with Supra

[Supra 2026.03.b0](native/) routed the overlap probe with an explicit PLL
and system clock switch. Fixing just PIN21 to buffer 2 and IO5 to 0
left the system buffer free. Supra selected 5. The verifier decodes the
compressed image and checks the tile selector of each of the 25 registers
against the routed netlist. All 15 external clock control bits match the
source image. The router chose a different path on 17 of the 112 input
selector bits used by the source engine. This comparison covers clock
assignment and control. Only the source image ran on the board.

The vendor timing report includes a −1.515 ns hold result between PLL
output 0 and HSE across the clock switch and 5.7% uncovered constraints.
The board test kept the clock source fixed. Live switching and timing
closure across clock sources remain unqualified.

To rebuild in a new directory, copy `native/top.v`, `native/pads.asf`
and `native/top.sdc` there, naming the last file `clocks.sdc`.

```sh
af --setup --design top --top_module top --device AGRV2KQ32 --verilog top.v
cp clocks.sdc top.sdc
cat pads.asf >> top.asf
yosys -c af_map.tcl top.v
af --batch --mode NATIVE --seed 1 -X 'set db_io_name_priority true'
```

## Reproducing the checks

Run `python3 verify.py` in this directory. It reconstructs each raw CSV
from 4 ns sample deltas and checks its original SHA-256, the frame timing,
the image CRC and clock selectors, the SRAM startup marker, the six rejected
register crossings and the restored ten-round result. Pass the path to
the development `ag32-fabric` executable to rebuild all nine images at their
winning seeds and rerun the six negative builds. [projects.zip](projects.zip)
contains the HDL, requests, constraints, images and logs. The final
Apple Silicon package ([SHA-256](archive.sha256)) reproduced the nine
loaded images byte for byte. The [replay log](replay.log) also covers the
20 buffer assignments. The [package check](package.log) exercises all
106 archive builds with the bundled Yosys. This is a local development
build. No release was published.

For the CLI probes use a Diretta Rust project, the [bench application](../ag32-io5-rate-2026-12-18/main.rs)
and the archived `weird.toml` and `fabric/probe.v`. The run used identical
project copies with the verified image in each build cache. Set
`WEIRDO_AG32_FABRIC` to the extracted package directory and
`WEIRDO_AG32_PROBE_CFG` to `ag32/agrv2k-tigard.cfg`. The [Tigard V1.1 setup](../ag32-dual-buffers-2026-12-19/README.md#diretta-v0-measurements)
uses UART TX for PIN21, SRST for IO5 and Logic Pro 8 D4 for IO14 at
250 MS/s with the 3.3 V threshold.

Hold UART break through startup. Close OpenOCD before running the
[pulse helper](../ag32-io5-rate-2026-12-18/pulse.c). For the reverse test
keep the same 12 Mbaud UART open with break asserted and call
`stimulus.exercise("reverse", pulse_path, tigard_serial, uart)`. For other
loads release break, close the UART and run
`python3 stimulus.py MODE PULSE TIGARD_SERIAL UART_DEVICE`. Use `div` for
the counter, `overlap` for concurrent stimulus or `read` for the forward
and negative probes. Stop each capture before the helper releases SRST.

| Board and boot | Rust | Embassy, Arduino and MicroPython | CLI and recovery |
| --- | --- | --- | --- |
| Diretta v0, AGRV2KQ32, experimental DAP SRAM | Blocking, executor none, hardware passed | Unsupported for this profile, unchanged | Source build and run. No flash, template, HAL or ABI changes. Restored wbig12 and matched [ten rounds](rounds.txt) |
