# Fixed outputs on every mapped L64 and L100 pin

The strict compiler routes all 49 L64 outputs together and all 78 L100
outputs together. Each test drives a different bit of a binary counter
on each pin. Reversing the assignments exercises a second placement of
the same design. The timing target was 10 MHz. These are software builds.
There was no L64 or L100 board available to measure the outputs.

| Package | Single new outputs | Left together | Right together | Bottom together | All, both orders |
| --- | ---: | ---: | ---: | ---: | ---: |
| L64 | 29 | 15 | 5 | 13 | 49 |
| L100 | 50 | 22 | 10 | 22 | 78 |

The [L64 fixture](../../../../../crates/weird-agrv2k/tests/fixtures/fabric/l64-ring)
and [L100 fixture](../../../../../crates/weird-agrv2k/tests/fixtures/fabric/l100-ring)
include the requests, constraints and recorded synthesis. The CLI lists
the mapped pins under `fixed_outputs` in `ag32-fabric --capabilities`.
[Supra rejects L100 PIN_73](../ag32-pad-free-packages-2026-12-13/README.md#l100-pin-73)
despite the device metadata reporting 79 user pins.

## How the routes were checked

The [project archive](projects.zip) contains 89 source builds with input
files, logs, validated routing and raw images. [verify.py](verify.py)
checks the CRC, PCF, pad ownership, the final two routed edges on the new
paths and the resulting pad cells. It checks all 79 new pin assignments
individually, six edge groups and four full-package builds. It uses the
[earlier top bank](../ag32-top-bank-2026-12-14/README.md) as the reference
for the top edge and the [four L48 paths](../ag32-l48-left-outputs-2026-12-14/README.md)
for the shared X0Y4 slots 0 through 3.

The two packages share some die pads. The 79 new package assignments
use 51 distinct pad sites. For 47 sites, the [route table](routes.csv)
names a [Supra control](../ag32-package-pads-2026-12-13/README.md) in which
the source logic mux is active, both feeder selector bits and both output
selector bits are set, and all four park bits are clear at the routed pad.
These comparisons establish matching field values. They do not establish
electrical behavior or prove the upstream signal by measurement.

Four sites use separately observed connections. X0Y3 slots 0 and 3 and
X20Y0 slot 0 use feeder codes in the Q32 vendor-hop table and terminal
connections in the pip-usage table. X8Y0 slot 2 uses both connections
from the pip-usage table and the corresponding X7Y0 RMUX08 code from a
vendor image. These choices keep feeders distinct within each tile and
avoid rejected routes. The strict pip refusal list remains in effect.

X1Y0 and X6Y0 are missing from the named cell map. The bottom row
patterns match the X7 and X8 templates shifted by 27 and 9 bytes per
word line, respectively. The idle reference images for both packages set
eight bits missing from the old default frame. Each pre-existing L64 and
L100 fixture now expects those eight bits and a recomputed CRC. The
[prior digests](prior-images.json) identify the earlier images. The build
selects the expanded graph only when an assignment needs a new path, so
unused pad resources do not move existing designs.

## Reproduce

Run the verifier without arguments for the saved data. Supply a packaged
engine to also rebuild all 89 projects and compare the complete images.
The [rejection checks](../ag32-mixed-outputs-2026-12-14/rejections.py)
exercise 16 invalid requests covering unsupported directions, duplicate,
missing and invalid bindings. See [results](rejections.log).

```sh
python3 verify.py
python3 verify.py /path/to/ag32-fabric
python3 ../ag32-mixed-outputs-2026-12-14/rejections.py /path/to/ag32-fabric
```

Package inputs, tristate and bidirectional ports, pin clocks and electrical
settings remain outside the L64 and L100 fixed-output profile.

## Regression results

The [local Apple Silicon archive](archive.sha256) reproduced all 89 projects,
the 54 earlier mixed projects with the corrected idle bits, and the 25
archive regression designs. All 16 invalid requests failed without creating
an image. The release test suite passed 1,244 parity cases and 31 end-to-end
builds. The optional database load test needs more than 400,000 pips and
passed on the 497,082-pip Q32 native-enable database. Import, round trip,
placement and routing tests passed on the 319,597-pip L100 database.
Both Q32 clock probes compiled.

The [Q32 rebuild](wbig12.log) used the [original 12-lane project](../ag32-l48-left-outputs-2026-12-14/q32-wbig12)
with seed 3. It matched all 99,944 bytes of the [board-tested image](../ag32-read-policy-release-2026-12-10/managed/wbig12/fabric.bin).
That run used the intermediate Apple Silicon archive with SHA-256
`46913e33a606e8bc8f738e0a7c7a4dd16b1d77ae9a00f6de14712aeecd29ca79`,
before the L64/L100 graph selection and diagnostics changed. No new
hardware measurement or public package release was made.
