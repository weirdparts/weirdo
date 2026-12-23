# Four RAM arrays on a shared Q32 pin clock

The Diretta v0 ran four 512 × 18 memories at once on PIN21 at 6 MHz,
for 36,864 bits of storage. Every pair and triple of sites also passed.
Each memory has a synchronous A reader and a full-word B writer. All ports
use the same clock and optional registered IO5 enable. These are autonomous
cores with no processor bus interface.

## Using the arrays

Use the [external clock configuration](../../firmware/ag32-toolchain/rust-toolchain.md)
and assign each array a distinct BEL from X13Y1_BRAM through X13Y4_BRAM.
Look for `pin_clock.max_common_arrays` equal to 4 in the engine capabilities.
The [four-bank example](../../../../../crates/weird-agrv2k/tests/fixtures/fabric/bank-1234/top.v)
includes the complete checker. Leave out initialization and lane masks.
[Earlier single-bank tests](../ag32-external-ram-sites-2026-12-17/README.md)
cover read-first collisions and independent clocks.

## Measurements

| Design | Images | IO14 transitions per run |
| --- | ---: | ---: |
| Every pair, triple and the full array | 11 | 16,250 |
| Gated pair and gated full array | 2 | 0 disabled, 16,250 enabled |
| Invert one expected bit in one bank at a time | 4 | 250 |
| Normal CLI, all four banks | 2 | 16,250 each, 0 when gated off |

Tigard drove PIN21 with 51,201 bytes of 0x55 at 12 Mbaud, 8N1. Logic Pro 8
recorded IO14 on D4 at 10 MS/s with a 3.3 V threshold. The
[enable control](../ag32-pin-gate-2026-12-10/tigard-enable-control.cfg)
drove IO5 on gated runs. The 10 MHz processor reached flag 0x50494e43
while the external clock was held low.

Each 1,024-clock frame writes 512 words per bank, then reads them back.
Rotating address bits changes the order for each bank. Each uses its own
data mask, complemented on alternate frames. One increment per successful
parallel comparison and eight reference increments per frame drive bit 3
of a counter. That gives 65 transitions per frame over 250 frames.
An incorrect comparison in any one bank leaves only the reference marker.
The verifier checks every interval, allowing one sample of quantization
plus 500 ppm for clock differences. No read-during-write result is scored.

All direct designs built at seed 1. Y2/Y3/Y4 needed 19 routing attempts.
The CLI selected seed 1 for the plain core and seed 3 for the gated core.
Those measurements establish working placements at the tested rate.
They do not establish clock limits, arbitrary design routability or
electrical margins on other packages.

## Reproduction

Run `python3 verify.py` here to verify the manifest, recover every captured
CSV digest, check the clock branches and physical selector bits, recompute
image CRCs and compare the ten restored wbig12 rounds. An optional path to
an extracted `bin/ag32-fabric` rebuilds all 19 images at their recorded
seeds and repeats five rejected builds. The probes used DAP SRAM loads.
No flash programming or wbig12 timing changes were involved.

[projects.zip](projects.zip) holds source, constraints, requests, images,
logs and the direct routed netlists. The CLI entries include the project
configuration and cores for a fresh Diretta Rust project with [main.rs](main.rs).
[refusals.zip](refusals.zip) records duplicate, invalid and missing sites,
initialized memory and a missing second clock. The [local Apple Silicon
archive](archive.sha256) passed [53 builds](package.log). It was built from
source with the development packaging scripts and has not been published.
