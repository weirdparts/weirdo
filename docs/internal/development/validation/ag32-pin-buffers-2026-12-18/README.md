# PIN21 clock buffer selection on Diretta v0

The Q32 source flow can use any one of the five physical clock buffers
seen in the [vendor counter builds](../ag32-clock-buffers-2026-12-09/README.md).
This is a choice of route for a single external clock. It does not create
five simultaneous domains. The processor keeps its own clock on buffer 5.

```toml
[env.prototype.fabric]
external_clock = { pin = "U0_RX", max_hz = 6000000, buffer = 4 }
lut_adders = true
```

The default is buffer 0. The IO5 enable and independent IO5 clock still
require buffer 0 on PIN21. The IO5 gate uses the same RMUX89 and OMUX14
as PIN21 buffers 3 and 4. The IO5 clock and PIN21 buffer 1 use IOMUX02.
Other combinations with IO5 have no bench record.

## Compiler checks

The CLI checks `pin_clock.single_clock_buffers` before consulting its cache.
It includes a nonzero choice in the cache key and passes `pin_clock_buffer`
in the format 1 request. Explicit zero produces the old request and cache key.
The logical source cell remains `AG32_PIN_CLKBUF0` and the net remains
`GCLK0`. The selected physical route changes the exclusive input wires,
the clock generator and the seam selector of each destination. System
clock inputs on split RAMs stay on buffer 5. The clock limit remains 6 MHz.

Each row below follows X13Y4 RMUX68. The two RMUX columns refer to X17Y4 and
X21Y4, the OMUX to X21Y4 and the IOMUX to X22Y4. The final column is the
inactive enable selector's payload byte, mask 0x04. Its row spacing changes
after buffer 2. The first bench attempt used uniform spacing and buffers
3 and 4 produced no edges. The corrected table matches all five images.

| Buffer | RMUX | RMUX | OMUX | IOMUX | Enable byte |
| --- | --- | --- | --- | --- | --- |
| 0 | 91 | 95 | 15 | 00 | 67793 |
| 1 | 81 | 28 | 04 | 02 | 68489 |
| 2 | 91 | 95 | 15 | 04 | 69185 |
| 3 | 91 | 89 | 14 | 06 | 70345 |
| 4 | 91 | 89 | 14 | 08 | 71041 |

The alternate CSV adds only previously missing edges. For an RMUX numbered
`n`, the ten selector cells in `pips_full.csv` start at `10 * (n % 6)`
in group `n // 6`. Use the numbered OMUX selector and the ten numbered
IOMUX cells from `pips_io.csv`. Read each value from byte `8 + byte` of
the matching uncompressed vendor image. The tests check all 81 selector
bits per path including zeros, both generator bits and the gate input.

## Measurements

Tigard UART TX drove PIN21. Logic Pro 8 D4 observed IO14 at 250 MS/s
with the 3.3 V setting. UART break held PIN21 low at SRAM startup. The
Rust program marked initialization with 0x50494e43. After releasing break
we sent 20,480 bytes of 0x55 at 12 Mbaud, 8N1, for 102,400 rising edges.
The burst test measures the resulting digital output. It does not establish
continuous operation, pad voltage margins, pulse quality or oscillator accuracy.

All four alternate buffers passed each of the first four probes below.
The split-clock loads and a second divider on buffer 4 went through
`weirdo run --no-monitor`. The four split projects have identical HDL and
different cache directories. For the negative control we inverted one bit
of the expected data for the third array on buffer 4. This preserved the
marker and suppressed every comparison-dependent edge.

| Probe | Observed IO14 transitions per burst | What the verifier checks |
| --- | ---: | --- |
| Divider | 102,400 | One output edge per input rising edge |
| 132-stage inverting ring of registers | 775 | One edge every 132 clocks, all 132 tile selectors |
| Four common-clock 512 × 18 RAMs | 6,500 | 100 frames of 512 matches and eight marker cycles |
| Four RAMs with system writes and PIN21 reads | 6,500 | Same count with different marker spacing, both port selectors per site |
| Wrong expected bit in the third split RAM | 100 | Only the frame markers remain |

The initial buffer 4 ring capture had the correct count but four long intervals.
The [first capture](captures/paused4.bin.gz) is retained separately and
excluded from the timing pass. Only the output was sampled, so the cause
is unresolved. A repeat with the same image passed at 22 µs per edge
within one 4 ns sample.

## Reproduction

Run `python3 verify.py` here to reconstruct and authenticate the analyzer
CSVs, check the intervals and verify the CRCs, selector banks and vendor
routes. Pass a packaged `bin/ag32-fabric` as the first argument to rebuild
the [archived projects](projects.zip) at their winning seeds. Project names
end with the physical buffer number. The archive includes the compiler
requests, HDL, constraints, startup logs and compatibility checks.

To repeat a CLI load, initialize a Diretta Rust project, copy [main.rs](main.rs)
into `src/` and use the archived `weird.toml` and `fabric/probe.v` from a
`split` or `cli` project. Point `WEIRDO_AG32_FABRIC` at the extracted local
development package and `WEIRDO_AG32_PROBE_CFG` at `ag32/agrv2k-tigard.cfg`.
Run `weirdo run --no-monitor` with PIN21 held low. Other probes use the
same SRAM application and the standard DAP load addresses. The
[archive checksum](archive.sha256) identifies the local Apple Silicon build.
The package passed [75 regression builds](package.log), including eight
alternate-buffer fixtures. All 18 archived images reproduced byte for byte.
The published release has not changed.

| Board and boot | Rust | Embassy, Arduino and MicroPython | CLI and recovery |
| --- | --- | --- | --- |
| Diretta v0 Q32, experimental DAP SRAM | Blocking, executor none | Unsupported for this profile, unchanged | Source build and run. No flash, template, HAL or ABI changes. Restored wbig12 and checked [ten rounds](rounds.txt) |
