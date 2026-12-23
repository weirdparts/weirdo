# L64 and L100 top-edge outputs, 2026-12-14

The source engine routed all 16 top-edge pins on L64 and all 24 on L100
in a single build per target. Both builds also passed with reversed pin order.
These are fixed-direction scalar outputs. The pin ranges come from the
[package bond maps](../ag32-package-pads-2026-12-13/README.md).

| Target | Package pins | Independent counter outputs |
| --- | --- | --- |
| [L64](source/L64-full) | 14–17, 20–31 | 16 |
| [L100](source/L100-full) | 23–26, 29–48 | 24 |

## Source reproduction

Run `python3 verify.py` here. It uses the standard library to check the 56
images, CRCs, placed output cells, per-net routes, pin assignments, selected
configuration bits, four Saleae captures and the final UART transcript.
The 40 individual pin builds and eight projects per target use seed 1,
a 10 MHz clock and a PCF. Build a copy of any directory under `source` with
`ag32-fabric build request.json` from that directory. Compare `fabric.bin`
against the decompressed `fabric.bin.gz`. A fresh source build reproduced
all 56 files byte for byte. Paths in saved logs and routed JSON are relative.

The local Apple Silicon archive in [packages.json](packages.json) uses
the current packaging script and embedded Yosys. Its filename retains the
existing release version. This is a local build, separate from published
downloads. The archive checker tests both advertised pin lists and the
full-bank images alongside the existing fixtures.

## What was compared with Supra

Supra 2026.03.b0 ran in NATIVE mode with seed 666 and
`db_io_name_priority true`. We built forward and reversed banks, then each
of the 36 pins outside the [earlier pairs](../ag32-large-top-outputs-2026-12-14/README.md).
A second sweep varied the counter width at X14. The four-bit counter on
L100 pin 47 supplied the chosen route for slot 2. Some paths from the
first builds had no reachable source in the compiler graph. Alternate
paths seen on the same die sites allowed all the feeders to coexist.

[Route observations](supra/routes.json) list die X, pad slot, source Y,
source RMUX, local RMUX and changed CFG_RMUX selects. The final two hops
came from decoded vendor route.tx paths. Selects came from differences
against the corresponding vendor idle image. Both package maps share
physical sites. The verifier looks up the path by die coordinates and
checks it on the output's own net. X19 slots 0 and 1 retain their earlier
pair routes.

Before the scratch directory disappeared, we compared the pad preamble,
9,506 mapped I/O bits, top-row CFG_RMUX fields and X14 masks against
the selected vendor controls across all 56 builds. This comparison covers
the pad and feeder configuration. Logic placement and upstream routing can
differ. The new raw Supra files were lost. The offline check uses the
extracted observations, the earlier retained vendor idle images and the
X14 deltas below. To regenerate the 41 new controls used here, run
`python3 supra/controls.py /path/to/new-directory` and run `sh run.sh`
inside each generated directory with Supra and its Yosys on PATH.

### X14 boundary

The named tables omit these payload offsets next to the RAM column.
Both idle images set six bits missing from the old compiler output,
mask 0xc0 at bytes 2169 and 2633 and mask 0x80 at 2170 and 2634.
Applying only those six changes and updating the CRC reproduces the new
hashes for both earlier pairs and both internal-only designs.

| Slot | Active path | Set byte/mask (hex mask) | Clear byte/mask (hex mask) |
| --- | --- | --- | --- |
| 0 | Y12 RMUX32 → Y13 RMUX08 → IOMUX00 | 429/03, 547/18 | 545/40, 546/80, 1009/40, 1010/80 |
| 2 | Y12 RMUX09 → Y13 RMUX12 → IOMUX02 | 2517/01, 2633/02, 2519/30 | 2169/40, 2170/80, 2633/40, 2634/80 |

## Shared die pads on the Diretta

Only the two three-output assignments per target were loaded into Q32 SRAM.
The Tigard loaded each exact image with the
[existing application](../ag32-read-policy-release-2026-12-10/managed/wbig12/app.bin).
Logic Pro 8 sampled at 100 MS/s with the 3.3 V setting. Every measured
half-period and rising-edge interval was within one sample of its target.

| Die site | L64 | L100 | Q32 lead | Channel | Normal MHz | Reversed MHz |
| --- | --- | --- | --- | --- | --- | --- |
| X19 Y13 slot 0 | 22 | 31 | 13 | 3 | 5.0001 | 1.25003 |
| X19 Y13 slot 1 | 21 | 30 | 12 | 6 | 2.50005 | 2.50005 |
| X18 Y13 slot 3 | 23 | 32 | 14 | 4 | 1.25003 | 5.0001 |

The board then ran the original `wbig12` image. All ten rounds of 1,000
updates matched the saved [baseline](../ag32-read-policy-release-2026-12-10/managed/wbig12/rounds.txt).
The full banks were tested in software. Physical L64 and L100 packages,
electrical timing, other edges and input modes remain unverified.
