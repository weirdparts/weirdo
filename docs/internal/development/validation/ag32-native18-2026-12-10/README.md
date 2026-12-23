# Native 512 x 18 Port-A RAM

Two normal SRAM projects now qualify all 18 data bits of one physical Q32
block at 10 MHz. They use the already released R2 engine and its existing
single-site clock profile. No engine admission, memory geometry or runtime API
was widened for these probes.

| Probe | Requests | Comparisons | Errors | Selected seed | Post-route fabric / lane Fmax |
| --- | ---: | ---: | ---: | ---: | --- |
| Full-word address/data walks | 10 | 138240 | 0 | 4 | 163.00 / 114.90 MHz |
| Continuous one-read-per-clock comparison | 3 | 30001077 | 0 | 1 | 37.56 / 89.11 MHz |

Both targets are 10 MHz. These Fmax values are model reports, not hardware
qualification at the higher rates. `python3 check-results.py` verifies raw
serial counts, mapped geometry, image CRCs and retained artifact hashes.

The full-word image is SHA-256
`dd08cd5e89ae7c1b5348208a32873c3226b89934f1a9720f63003a3a4bf87358`.
The continuous-read image is
`476e3256e37f79eeb4371c9c5007a62a2f6e7d733246406e158971866e4c697f`.
Each image was rebuilt byte-identically from its frozen generated request with
per-attempt replay netlists retained. This is an additional same-host rebuild,
not an independent builder attestation.

## Exact shape and observations

Each project declares a single `reg [17:0] words [0:511]`. The mapped netlist
contains exactly one `ALTA_BRAM9K` with `PORTA_WIDTH=00000`, the native x18 mode,
and 18 live input and output bits. The full-word probe has 18 distinct input
bits and 18 distinct output bits. The continuous pattern shares five input
signals, but keeps all 18 output bits distinct. `mapped-memory.json` records
the controls and connection counts. The R2 single-site clock guard admits
X13Y4 only, despite listing four physical BRAM BELs in the device graph.
Port B is inactive: Clk1 is zero and ClkEn1 is zero. Both byte enables on
Port A are held high. Read and write share the Port-A address.

The CPU probe walks all nine address bits and all eighteen data bits over all
512 words, including the high two data bits. Each request performs 27 patterns
and 13824 comparisons. The test writes every word before reading it. A one-word
output register follows the memory's registered output. For each read, firmware
sets address register 0, writes register 2 as a settling transaction and reads
data register 1. This qualifies that exact buffered readout, including its
additional clock of latency.

The continuous probe fills all 512 words and then changes the read address on
every clock. It compares the registered data with the previous address's word,
skipping the first pipeline cycle. It checks all 18 output bits, wraps through
the address space repeatedly and resets its counters for each request. The
138240 independent full-word comparisons complement this structured read
pattern; the latter alone would not distinguish every data-line swap.

An earlier direct word-to-bus version failed placement before routing. Its
representative log identifies a fixed-input conduction failure from `q[10]`.
Adding the output register produced the qualified CPU probe. The failed source,
request and log are retained in `direct-read-placement-failure/`. This does not
establish that every direct-read x18 design can place or route.

The board was restored through the normal CLI to released R2 `wbig12`. A fresh
round passed 1000 parallel lane updates, the original combinational sum and CRC
with zero errors. Both restore logs are retained.

## Limits and runtime impact

This record qualifies the exact Q32, single-block x18, Port-A, shared-address,
10 MHz shapes above. It does not qualify other clocks, byte-enable patterns,
read/write collision behavior, arbitrary initial contents, live Port-B modes,
additional blocks or other packages. It adds native full-word evidence to the
[separate 512 x 16 composition](../ag32-ram16-2026-12-10/README.md), which consumes
two physical blocks and retains its own qualified shape.

| Board/part and boot mode | Rust | Embassy | Arduino | MicroPython | Weirdo/templates | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| Diretta Q32, exact x18 SRAM probes | Hardware-passed normal blocking runtime | Unsupported AG32 adapter | Unsupported AG32 adapter | Unsupported AG32 adapter | Source CLI with bundled SDK and unmodified released R2 engine; normal build/upload passed | SRAM only, no persistent change |
| Other shapes, clocks or packages | Not qualified by this record | Not affected | Not affected | Not affected | No broader support claim | Not affected |

No HAL, startup, ABI, package definition or release package changed for these
probes. Nonzero initialization and electrical or temperature/voltage corners
remain outside these observations.
