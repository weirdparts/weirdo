# Single-block 512 x 16 RAM

An ordinary `reg [15:0] words [0:511]` now has hardware qualification in one
physical RAM block on Diretta Q32 at configured 10 and 20 MHz fabric clocks.
Both CPU probes pass 128000 address/data comparisons each, and both continuous
read probes pass exactly 30000000 comparisons each with one-clock latency.
All accepted comparisons report zero errors. This extends the preceding
[two-array composition](../ag32-ram16-2026-12-10/README.md) with a separately
tested single-array implementation and a higher clock rate.

## Mapping and projects

Each project was created by the R1 CLI and uses its bundled SDK, unmodified
released engine and bundled Yosys. The normal build/run helper clears development
overrides and selects only the Tigard probe configuration. `environment.json`
identifies the CLI and released engine. Projects pin `2026.12.10-r1` and use
SRAM boot, HSE 8 MHz and explicit `BEL = "X13Y4_BRAM"` memory placement.

The mapper pads the logical word into one physical x18 Port-A array. It does
not select a physical x16 mode or split the word across two byte arrays.
The mapped netlists have `PORTA_WIDTH=00000`, sixteen distinct live read bits,
full-word writes, constant byte enables and inactive Port B. The CPU design has
sixteen distinct data inputs; the structured continuous pattern shares input
signals. `mapped-memory.json` and compressed per-attempt netlists retain the
geometry and connections. Each of the four positive images is reproduced
byte-identically from its frozen source/request using the source engine and
released Yosys. This is a same-host consistency check, not an independent
builder attestation.

| Project | Clock | Fabric SHA-256 |
| --- | ---: | --- |
| CPU walks | 10 MHz | `b1d16db99cb4bb8bfa32111d85c555602c34257a6c91a097894a75298f2782ce` |
| Continuous reads | 10 MHz | `670841a04a2540cb69e89a6d2f1f285d100a319133295e6b81db9d76d7e00304` |
| CPU walks | 20 MHz | `c010ce2e6c87f9f0bd84fca8e9d00ebd0e041643f6341c64578b547ff0112ecb` |
| Continuous reads | 20 MHz | `01e2223824fcad70ffd6d034c7093945ad13fe4366c9f449b2a78b27c27c5778` |

## Hardware observations

Each CPU request writes and reads 25 patterns across all 512 words: nine
walking address bits and sixteen walking data bits with alternating polarity.
Ten requests at each rate pass 12800 comparisons per request. The synchronous
read's output reaches the CPU directly, with no additional `qout` register.
Firmware issues a separate settling transaction before reading it.

The continuous probe first fills every address with a distinctive 16-bit
pattern. It then changes the read address every clock, compares against the
previous address's expected word, skips the first pipeline sample and stops
after exactly ten million comparisons. Three requests pass at each rate.
The counters freeze before firmware reads them. A separate 10 MHz negative
image XORs bit zero of the expected value. It reports ten million errors in ten
million comparisons. The negative RTL, firmware, image and raw serial result
are retained, separately from accepted images.

Every tested word is initialized before reading; startup contents are outside
this qualification. Read/write collision behavior, separate read/write ports,
dynamic byte enables, independent clocks and other physical widths are not
tested here. The 20 MHz result qualifies these exact full-word projects; it
does not broaden the registered masked-write profile beyond its 10 MHz limit.
These are configured fabric clock rates using the existing PLL implementation,
not new oscilloscope measurements or electrical corner qualification.

The board was restored through ordinary SRAM upload to the fresh managed R1
`wbig12` image retained in the [masked release record](../ag32-masked-release-2026-12-10/README.md).
Ten further 1000-step rounds pass parallel lane, immediate combinational sum
and CRC checks. No persistent writes occur.

## Regression and runtime impact

The new seventh golden fixture records real Yosys synthesis of the ordinary
16-bit declaration and reproduces the accepted 10 MHz CPU image. All seven
goldens pass, keeping the preceding six images unchanged. All-target Clippy
passes with warnings denied. Formatting, Markdown links and the 48-page
documentation build pass. Production engine, HAL, startup, ABI, linker,
board resolver, runtime adapters and release assets are unchanged, so the
preceding source unit/parity checks remain applicable. The initial 20 MHz host
link ran out of disk; removing completed, regenerable device caches allowed
the unchanged build to pass. The failed log and cleanup paths are retained.

| Board/part and boot mode | Rust | Embassy | Arduino | MicroPython | Weirdo/templates | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| Diretta Q32 SRAM, exact single-block full-word x16 projects at 10/20 MHz | Hardware-passed CPU and continuous-read probes | Unsupported AG32 adapter | Unsupported | Unsupported | Fresh R1 projects and normal released build/run passed | SRAM only, unchanged |
| Masked RAM, other modes/clocks, persistent boot | No new qualification | Not affected | Not affected | Not affected | Existing restrictions retained | Existing SWD recovery unchanged |
| Other packages or electrical corners | No hardware qualification | Unsupported | Unsupported | Unsupported | No new claims | Not affected |

Run `python3 check-results.py` here to verify serial counts, exact image and
firmware hashes, mapped geometry, image CRCs and the restored workload offline.
The [roadmap](../../firmware/ag32-toolchain/roadmap.md) retains the broader
clock, placement, RAM-mode and package/electrical gaps.
