# Two independent clocks on any pair of Diretta Q32 buffers

The source CLI and engine support all 20 ordered assignments of PIN21
and IO5 to two distinct buffers in 0 through 4. This retains the existing
two clock domains. The processor still runs at 10 MHz from its own PLL.

```toml
[env.prototype.fabric]
external_clock = { pin = "U0_RX", max_hz = 6000000, buffer = 3, second = "IO5", second_buffer = 4, second_max_hz = 7500000 }
lut_adders = true
```

The logical clocks stay `clk` (PIN21) and `clk2` (IO5). Omitting both
buffer keys keeps the original pair (0, 1), request format and cache
identity. If PIN21 uses buffer 1 and `second_buffer` is absent, IO5 uses
buffer 0. In every other case the IO5 default is 1. The CLI rejects an
orphan `second_buffer`, repeated buffers and indices outside 0 through 4.
IO5 cannot simultaneously act as a gate.

For a nondefault pair, both indices must appear in the engine's
`pin_clock.independent_clock_buffers` capability. The CLI checks this before
reusing a cached build. The request uses `pin_clock_buffer` for PIN21
(default 0) and `pin_clock2_buffer` for IO5. The latter requires a surviving
second clock after synthesis. The optional `pin_clock2_hz` continues to
control its independent timing budget. See the [burst qualification](../ag32-io5-rate-2026-12-18/README.md).

## Routing evidence

The [PIN21 path](../ag32-pin-buffers-2026-12-18/README.md) for each
physical buffer remains unchanged. IO5 starts at X22Y3 InputMUX02 and
crosses a fixed connection to X21Y3 BufMUX01. The table shows the next
three selectors. The final X22Y4 IOMUX number is twice the IO5 buffer
index. The odd IOMUX next to each clock input selects the inactive gate.

| PIN21 buffer | PIN21 OMUX | IO5 X21Y3 RMUX | IO5 X21Y4 RMUX | IO5 X21Y4 OMUX |
| --- | --- | --- | --- | --- |
| 0 or 2 | 15 | 19 | 88 | 14 |
| 1 | 04 | 19 | 88 | 14 |
| 3 or 4 | 14 | 09 | 29 | 04 |

There are 81 PIN21 selector bits and 31 IO5 selector bits. The Rust test
checks that both sets and the six global control bits are disjoint.
Each logic tile selects the buffer assigned to its domain. Each RAM port
selects its own buffer, including when the IO5 clock occupies buffer 0.

The [native reference images](native/) are Supra 2026.03.b0 builds of
[top.v](native/top.v). For `pAB-S.bin`, A is the PIN21 buffer, B is the
IO5 buffer and S is the placement seed. To regenerate one in a fresh
directory, set shell variables `a`, `b` and `seed` accordingly.

```sh
af --setup --design top --top_module top --device AGRV2KQ32 --verilog top.v
echo "set_instance_assignment -extension -name FIXED_COORD -to clock_buffer {22 4 $a}" >> top.asf
echo "set_instance_assignment -extension -name FIXED_COORD -to second_buffer {22 4 $b}" >> top.asf
yosys -c af_map.tcl top.v
af --batch --mode NATIVE --seed "$seed" -X 'set db_io_name_priority true'
```

The verifier decodes each native payload with LZW and checks all 31 IO5
bits, including zeros. For each pair it combines the IO5 path with the
independently observed PIN21 route. The board ran source-built images.

## Diretta v0 measurements

Tigard V1.1 UART TX drove PIN21 and channel B SRST drove IO5. Logic Pro 8
recorded IO14 on D4 at 250 MS/s with the 3.3 V threshold. The SRAM program
wrote 0x50494e43 after initialization with PIN21 held low by UART break.
Every [capture](../ag32-evidence/ag32-dual-buffers-2026-12-19.sha256) records a separate load.

| Probe | Pairs in PIN21, IO5 order | Observed IO14 transitions per load |
| --- | --- | --- |
| Two independent counters | All 20 distinct pairs | 51,200 from PIN21 then 65,536 from IO5 |
| Four PIN21 writers and four IO5 readers | 10, 34, 21, 42, 03 | 16,640 |
| Round trip through four RAMs | 10, 43 | 16,640 |
| Round trip with an incorrect comparison bit | 43 | 256 |

The counter probe XORs the high bit of a two-bit PIN21 counter with a
one-bit IO5 toggle. The 20,480 bytes of 0x55 at 12 Mbaud supplied 102,400
PIN21 rising edges. The output changed every two clocks. With PIN21
stationary the IO5 burst then produced one transition per input pulse.
This distinguishes the clock assignments even when the indices swap.
USB packet boundaries can stretch intervals. The observations qualify
6 MHz PIN21 and 7.5 MHz IO5 bursts, with continuous operation, electrical
margins and asynchronous register crossings still outside this test.

The RAM probes use all four 512 × 18 sites at X13Y1 through X13Y4. In
the round trip, IO5 first fills banks 1 and 3 while PIN21 is held low.
PIN21 then reads and transforms those words and writes banks 2 and 4.
Finally IO5 checks the returned words. Each 1,024-cycle read frame adds
eight marker increments and up to 512 matching-word increments. Bit 3
of the counter changes 65 times per passing frame. Flipping one expected
bit on the second return path left only the marker in all 256 frames.
Host pauses occur at 2,048-pulse block boundaries. The verifier checks
the expected interval sequence within each block and its minimum duration
across block boundaries.

## Verification and bench replay

Run `python3 verify.py` in this directory. The verifier checks the
[manifest](manifest.json), reconstructs the original CSVs from 4 ns
sample deltas, compares each CSV digest and validates the transition
intervals. It also checks the bitstream CRC, both physical routes and
the selected clock inputs. Supply a path to the extracted
`bin/ag32-fabric` as its first argument to rebuild all 28 images at their
winning seeds. All reproduced byte for byte with the
[local Apple Silicon package](archive.sha256). The package passed [103 regression builds](package.log) across two
runs, 20 buffer pairs and 83 existing fixtures and variants. The managed
release is unchanged.

The [projects](projects.zip) contain the compiler requests, HDL, constraints,
images and logs. The final two digits in each name give the PIN21 and
IO5 buffers in that order. The `div` projects used the standard SRAM DAP
loader. The eight RAM projects used the normal CLI. The compatibility
logs include refusals by the previous engine and cache reuse with
implicit IO5 buffers. The CLI loaded the verified cache entries in
separate copies of the project with identical source and board files.

To repeat a RAM load, initialize a Diretta Rust project, copy the
[bench application](../ag32-io5-rate-2026-12-18/main.rs) into `src/`
and install the chosen archived `weird.toml` and `fabric/probe.v`.
Set `WEIRDO_AG32_FABRIC` to the extracted development package directory
and `WEIRDO_AG32_PROBE_CFG` to `ag32/agrv2k-tigard.cfg`. Build the
[Tigard pulse helper](../ag32-io5-rate-2026-12-18/pulse.c) with libftdi1
and use pyserial for [stimulus.py](stimulus.py).

With the wiring above and no competing drivers, open the UART at 12 Mbaud
and hold PIN21 low with break before `weirdo run --no-monitor`. Check the
initialization marker at 0x20001020 and close OpenOCD before driving
channel B. For `div` and `read`, release break, close the UART and run
`python3 stimulus.py MODE PULSE TIGARD_SERIAL UART_DEVICE`. For `mixed`
and `negative`, keep the same UART open with break asserted and call
`stimulus.exercise(mode, pulse_path, tigard_serial, uart)` from the
loading process. Follow the prompts to capture D4. Stop recording before
the pulse helper closes, as releasing SRST can introduce another edge.

| Board and boot | Rust | Embassy, Arduino and MicroPython | CLI and recovery |
| --- | --- | --- | --- |
| Diretta v0, AGRV2KQ32, experimental DAP SRAM | Blocking, executor none, hardware passed | Unsupported for this profile, unchanged | Source build and run. No flash, template, HAL or ABI changes. Restored wbig12 and matched [ten rounds](rounds.txt) |
