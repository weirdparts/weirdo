# Diretta Q32 external clock distribution

PIN21 through buffer 0 reached one register on **each of the 132 logic
tiles** in the same design. Both the free-running and IO5-enabled versions
passed on the Diretta. At a nominal 6 MHz input, each 264,000-edge burst
gave exactly 2,000 transitions on IO14. The same burst with IO5 low gave
zero. The source engine now accepts a declared maximum up to 6,000,000 Hz.
The published 2026.12.10-r2 engine remains limited to 500,000 Hz.

## Circuit and checks

The two `snake` projects in [projects.zip](projects.zip) put a 132-stage
shift register across X1–12 Y1–4 and X14–20 Y1–12. The last stage feeds
back through an inverter and drives IO14. From an all-zero start the output
changes level every 132 rising edges. A stopped stage anywhere in the loop
prevents sustained toggling. The stage inputs use LUT input 0 at SLICE1.
The first attempt using SLICE0 throughout failed to route the data path at
X14Y4 to X14Y5. This test establishes clock reach, without guaranteeing
arbitrary data placement or routing.

Each placed register has its own GCLK0 leaf. The verifier checks the full
set of leaves, register connectivity, the tile clock select bit and all
six seam bits for each clocked tile. It also checks image headers, CRCs,
81 clock-entry bits, the registered-enable mode and the 31 IO5 selector
bits when present. The two images first loaded with the earlier 500 kHz
timing request match the corresponding final 6 MHz builds byte for byte.
The changed request sets the timing goal. The external source supplies
the physical frequency.

| Project | Registers | Tiles used, plain / enabled | Check |
| --- | ---: | ---: | --- |
| Original counter | 8 | 1 / 1 | Both at X19Y12, original plain image unchanged |
| Automatic placement | 17 | 2 / 2 | First size above a single tile |
| Automatic placement | 132 | 9 / 9 | No location constraints |
| Automatic placement | 256 | 18 / 19 | No location constraints |
| Constrained shift register | 132 | 132 / 132 | SRAM load and Logic Pro captures |
| Normal CLI shift register | 132 | Automatic | SRAM run, startup marker and Logic Pro captures |

## Bench

Tigard UART TX drives U0_RX (PIN21). A continuous 8N1 stream of 0x55
provides five rising edges per ten bit periods. At 12 Mbaud this is a
nominal 6 MHz square wave. A 0x00 byte supplies just one rising edge.
Logic Pro 8 channel 4 sampled IO14 at 10 MS/s with the 3.3 V setting.
The analyzer measures the divided **output**. Input rate follows from
the stimulus and is corroborated by 22 µs output intervals. This is a
single-board functional test. Input waveform, skew, jitter, voltage and
temperature margins remain unmeasured.

| UART stimulus | Bytes | Output transitions in each all-tile build |
| --- | ---: | ---: |
| Idle | 0 | 0 |
| 9,600 baud | 132 | 5 |
| 115,200 baud | 528 | 20 |
| 115,200 baud, 0x00 | 1,320 | 10 |
| 1 Mbaud | 2,640 | 100 |
| 2, 3, 6 and 12 Mbaud | 5,280 per rate | 200 per rate |
| 12 Mbaud long burst | 52,800 | 2,000 |
| IO5 low at 1 and 12 Mbaud, gated only | 2,640 and 52,800 | 0 and 0 |

The all-tile images used the [SRAM loader](../ag32-pin-gate-2026-12-10/load-sram.py)
and [Tigard gate control](../ag32-pin-gate-2026-12-10/tigard-enable-control.cfg).
The two CLI images used `weirdo run --no-monitor` with
`WEIRDO_AG32_PROBE_CFG=ag32/agrv2k-tigard.cfg`. Both reached the marker
0x50494e43 at 0x20001020 while UART break held the external clock low.
The long burst then gave 2,000 transitions each, plus zero in a separate
disabled run. Across 25 CSVs there are 9,870 expected transitions. After
restoring the saved wbig12 SRAM pair, all ten 1,000-update rounds matched
the [release record](../ag32-read-policy-release-2026-12-10/managed/wbig12/rounds.txt).

## Reproduction and limits

Run `python3 verify.py` here for the offline checks. An optional argument,
the path to the extracted package's `bin/ag32-fabric`, also rebuilds all
12 images using their winning seeds and compares every byte. The two CLI
builds selected seed 4. The remaining builds used seed 1. Project paths in
the archive are relative and the routed JSONs are compacted. The archive
digest in [archive.sha256](archive.sha256) identifies the **local** Apple
Silicon toolchain build used for the [33 fixture checks](package.log).
It uses the existing packaging version label and has not been published.

To build the CLI example, initialize a Diretta Rust project with the source
CLI and copy the [project files](project/weird.toml) over it, including
`src/main.rs` and `fabric/counter.v`. Set `WEIRDO_AG32_FABRIC` to the
extracted development package root. Run `weirdo build`. Add
`enable = "IO5"` inside the external clock table for the gated variant.
The installed 500 kHz engine rejects this rate before probe access.

| Runtime or path | Scope |
| --- | --- |
| Blocking Rust on Diretta | SRAM, autonomous fabric, independent 10 MHz processor clock |
| Flash boot | External clock refused, no persistent changes |
| Embassy, Arduino and MicroPython | No new AG32 support or runtime changes |
| Other packages | No new pin clock paths or hardware qualification |

No BRAM or processor-facing fabric ports, additional pin sources, or
independent clock domains are enabled by this test. The PLL path is unchanged.
