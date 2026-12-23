# Tri-state outputs and bidirectional I/O on L64 and L100

The source compiler routes runtime output enables and simultaneous pad
readback on all 49 mapped L64 leads and all 78 mapped L100 leads. The
[CLI example](../../firmware/ag32-toolchain/rust-toolchain.md#building-fabric-for-l64-and-l100)
shows the RTL and PCF for a bidirectional pin. The packaged engine reports
`dynamic_outputs` and `bidirectional` in `--capabilities`.

This is software validation on the shared AGRV2K die. No L64 or L100 board
was available. Drive strength, leakage, turnaround time, pin clocks and
electrical behavior on either package still need bench measurements.

## Compiler tests

The [274 projects](projects.zip) contain RTL, constraints, requests, routed
netlists, build logs and uncompressed images. All use strict routing. The
[local Apple Silicon build](archive.sha256) includes Yosys. Its version
string follows the source tree and the hash identifies this local build.
No release was published.

| Designs | What each design checks |
| ---: | --- |
| 254 | Drive each lead from separate data and enable inputs, first as an output and then as a bidirectional pad with inverted readback on another lead. |
| 4 | Drive zero or release the pad, with and without readback on each package. |
| 4 | Use separate shared processor data and enable signals across every pad. The bidirectional variants XOR all receivers into processor readback. |
| 4 | Shift independent data and enable bits through 98 or 156 registers clocked at a 10 MHz target. Each pair controls one pad. The bidirectional variants retain full readback. |
| 8 | Rotate inputs, outputs, active-low tri-state drivers and bidirectional constant-high drivers through all four positions in bond-map order. Read back the XOR of all receivers. |

Seed 1 worked except on two projects. The L100 bidirectional shift register
used seed 4 after seeds 1 and 2 failed to route. The third L64 mixed
assignment used seed 2 after seed 1 needed an uncharacterized route through
X14Y8. The compiler rejected that image. The successful builds retained
the normal routing and bitstream checks.

The [verifier](verify.py) checks CRCs, selected pad and feeder fields,
receiver enables and input routes, and 19,731 unused pad configurations.
It compares data paths with the [fixed output images](../ag32-output-ring-2026-12-14/README.md)
and checks both enable hops on their own routed net. It reconstructs each
placed LUT's Boolean function, assigning separate variables to every input
and sampling cycle. This checks data, enable polarity, the age of each
serial bit, readback parity and the absence of extra registers. The
[negative tests](rejections.log) cover missing or duplicate assignments,
unmapped leads and unsupported input clocks.

## Vendor evidence

[148 Supra builds](controls.zip) use independent XOR functions for data
and enable. Each control exercises the same slot on multiple tiles. The
[build script](run.sh) maps the combined buffer to one native `alta_rio`
so data, enable and readback share the PCF location. The default split
mapping could place the two directions on separate pads. The verifier
checks each final coordinate, receiver flag and direction, decompresses
the vendor images and checks their CRCs.

[Each route](routes.csv) names the pad, upstream logic tile and RMUX,
local feeder, two absolute feeder selectors and a control that used that
enable path on that pad. Across both packages there are 79 distinct sites.
To infer the upstream RMUX, the verifier intersects active RMUX indices
and distances in the four inward tiles across controls using the same
local selector pair and feeder on the same edge. Each selected code has
at least two observations and exactly one common source. This inference
assumes that the edge pattern repeats between tiles. The top tile at X14
uses the X15 field positions displaced by 36 bits in MSB-first order.

On the top and bottom edges the enable terminal is four positions after
the data terminal. On the sides it is six positions after it. The local
feeder is the terminal selection times that spacing, plus one for side
enable slots 2 through 5. Data and enable feeders are distinct even
with every pad active.

[Thirteen additional builds](patterns.zip) identify each receiver bit
independently. Number the bonded pins from one in ascending lead order.
Pattern *i* uses a pin as an input when bit *i* of its number is set.
Across six L64 patterns or seven L100 patterns, each changed preamble bit
has a unique nonzero signature. All 127 agree with the [earlier input
map](../ag32-input-ring-2026-12-14/README.md).

## Reproduce

Run these commands in this directory with Python 3. The first uses only
the standard library and the repository. Supplying the packaged executable
also rebuilds all projects in temporary directories and compares every byte.

```sh
python3 verify.py
python3 verify.py /path/to/ag32-fabric
python3 ../ag32-mixed-outputs-2026-12-14/rejections.py /path/to/ag32-fabric
```

To repeat a vendor build, extract either vendor archive into a scratch
directory. From a project directory such as `L64-io-1-7`, run
`bash /path/to/run.sh` in an amd64 Ubuntu 24.04 container with the
Supra 2026.03.b0 installation at `/supra/Supra-2026.03.b0`. The directory
name supplies the package and seed. The archives contain generated
project files and omit the vendor installation.

The same executable also rebuilt the [Q32 wbig12 project](../ag32-l48-left-outputs-2026-12-14/q32-wbig12)
with seed 3. The [build log](wbig12.log) records the timing checks.
The [image hash](wbig12.sha256) matches the [previously tested image](../ag32-read-policy-release-2026-12-10/managed/wbig12/fabric.bin)
byte for byte. This preserves the parallel 12-lane update and original sum
readout timing.
