# Clocking Diretta block RAM from PIN21

The source engine now accepts one 512 × 18 simple dual-port RAM at X13Y4.
Port A reads synchronously and port B writes whole words on the **same
rising edge** of PIN21 through global buffer 0. A same-address read during
a write returns the previous contents. Optional IO5 gating applies to the
RAM and its logic together. The maximum declared input rate is 6 MHz.

The Diretta returned the expected output pattern for **1,295,360 positive
word comparisons**, including 384,000 same-address write edges. The negative
controls deliberately compared 256,000 words against incorrect data. They
produced just the expected heartbeat. Six disabled bursts gave no output
transitions. The processor started with UART break holding the input low
in both normal CLI runs.

## Compiler and placement

The original [source build](prior.log) refused all RAM on this clock.
Before and after routing the compiler checks the inferred x18 mapping, the
site, the clock owner of both ports, the port modes and the fixed controls.
Before packing both byte enables must be high. After routing the mask nets
must be private and undriven. The regression mutates a retained route to
exercise wrong ports, conflicting clock owners, mode fields, mask
aliases, placement and domain overrides.

The logical clock route still contains the shared GCLK0 RAM branch. Physical
clock selection is a separate step. Each of the two RAM clock inputs owns a
six-bit bank. The writer removes the default processor selection and selects
buffer 0 in each bank (indices 0 and 6). The verifier reads both banks
directly from each image.

The first unconditional writer [failed during packing](placement-before.log).
The data input drivers took the only location available to re-drive read bit
12. A permanent high write enable now invokes the same check for output space
as a variable enable. The [successful run](placement-after.log) reserves
X14Y4_SLICE0 input 1 for the identity LUT before placing the input drivers.
The RAM read latency is unchanged.

## Repeat the bench test

Use the existing Diretta wiring. Tigard UART TX drives PIN21, the
[Tigard GPIO configuration](../ag32-pin-gate-2026-12-10/tigard-enable-control.cfg)
drives PIN5, and Logic Pro 8 D4 samples PIN14 at 10 MS/s with the 3.3 V
setting. The standalone builds use the [RC SRAM loader](../ag32-pin-gate-2026-12-10/load-sram.py).
Hold UART break while loading the image. Release break, start acquisition,
wait 1.3 seconds, then send 0x55 as 8N1 at 12 Mbaud. Flush the UART and wait
0.2 seconds before stopping acquisition. For each gated run send the same
burst with IO5 low first, then repeat with IO5 high.

A 0x55 byte supplies five rising edges. A standard burst is 51,201 bytes,
or 250 complete 1,024-clock frames plus five clocks to drain the comparison
pipeline. The spare clocks fall before the next marker. Each frame writes
512 words and checks all 512 addresses in the second half. Eight marker
increments at steps 64–71 keep the output observable even when every
comparison fails. The output is bit 3 of the count of marker and successful
comparison increments. A correct frame therefore produces one marker and
64 other transitions. A missed comparison reduces the final count because
the expected total increments are divisible by eight. In the wrong-data
control, fewer than eight unexpected matches would be below this readout's
resolution. The verifier checks each interval as well as the total.

| Image pair in [projects.zip](projects.zip) | Activity in the checked half | Frames, both modes combined | Positive comparisons |
| --- | --- | ---: | ---: |
| good | Read ascending, alternating pattern polarity by frame | 530 | 271,360 |
| reverse | Read descending, B addresses still ascending | 500 | 256,000 |
| collision | Overwrite with the complement on alternate frames | 500 | 256,000 |
| always | Overwrite with the complement on every checked edge | 500 | 256,000 |
| cli | Ascending, built as an autonomous project core | 500 | 256,000 |
| bad | Flip one expected bit in every word | 500 | Negative control |

Each pair has a free-running and an IO5-enabled build. The free-running
good image received three successive bursts of 5,121 and 51,200 bytes at
12 Mbaud, then 1,024 bytes at 115,200 baud. Together those supply 280 frames.
The other active runs use the standard burst. The check covers 20 traces
and 164,950 output transitions. The 6 MHz input rate is inferred from the
UART stream and the divided output intervals. The analyzer samples the
output only. Electrical margins and temperature variation remain unmeasured.

## Rebuild

Run `python3 verify.py` from here for the offline checks. Pass the path to
an extracted development package's `bin/ag32-fabric` as the optional first
argument to rebuild all twelve designs at their winning seeds, compare
every byte, and check the same records. The zip contains the source,
constraints, requests, logs and images, with routed documents for the ten
standalone designs. Local paths are normalized. The [CLI project settings](project/weird.toml) and source are alongside the archive.

The [negative cases](refusals.zip) cover the wrong site, an omitted site,
a masked writer and a separate read clock. All four fail before emission.
Replay checks the recorded diagnostic for each case and confirms that the
compiler writes no fabric image.

For the CLI project run `weirdo init test --board diretta --runtime rust`
with the source CLI and copy the contents of `project/` over the generated
project. Set `WEIRDO_AG32_FABRIC` to the extracted development package
directory. Run `weirdo build` inside the project. Add `enable = "IO5"`
to the inline external clock table for the gated version. The recorded
`weirdo run --no-monitor` runs used
`WEIRDO_AG32_PROBE_CFG=ag32/agrv2k-tigard.cfg`. Both runs reached the marker
0x50494e43 at 0x20001020 before releasing break. The CLI package used for
these runs is identified by [cli-package.sha256](cli-package.sha256).
The [final Apple Silicon package](archive.sha256) additionally includes the
unconditional-write placement fix. Its bundled Yosys and engine reproduced
all 12 bench images at the selected seeds and all [36 package fixtures](final-package.log). Both are local builds under the
existing version label. No managed release changed.

| Board and boot | Rust | Embassy | Arduino | MicroPython | Weirdo and templates | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| Diretta Q32 SRAM | Blocking, hardware passed | Unsupported on AG32 | Unsupported on AG32 | Unsupported on AG32 | Normal source CLI, bundled SDK, templates unchanged | Tigard SWD, [wbig12 restored](restore.log), [ten rounds matched](rounds.txt) |
| Persistent boot | External clock refused | Unsupported | Unsupported | Unsupported | No changes | Flash untouched |

Other RAM sites, masked or initialized pin-clock RAM, additional clock
sources and independent port clocks remain outside this profile. The
[earlier independent-clock evidence](../ag32-split-ram-clock-2026-12-11/README.md)
uses vendor images.
