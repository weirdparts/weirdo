# Fixed inputs on L64 and L100

The source compiler accepts a scalar input on each of the 49 mapped L64 pins
and each of the 78 mapped L100 pins. The [project archive](projects.zip)
contains a single-input inverter for each assignment and three bank designs
per package. One XORs all inputs into processor readback. The other two
alternate inputs and outputs in bond-map order, swapping directions between
builds. Each output is the XOR of two adjacent inputs in that order.
Each bank design was also built with one and two stages of input registers
clocked by `MCU_BUS_CLOCK`. All 145 projects use the normal strict routing
checks. The 127 inverters, six combinational banks and six two-stage banks
use seed 1. Four single-stage banks use seed 1. L100 single-stage readback
needed seed 2, and the L100 single-stage even bank needed seed 4 after
seeds 1 through 3 failed to route.

Only the two-stage projects have register-to-register paths. Those six
passed the 10 MHz timing target in the model. A single stage has no
interior clocked path here, so the single-stage requests omit an explicit
frequency target. The verifier checks each register clock and preserves
cycle offsets when composing the LUT functions. It checks the steady-state
logic after the requested number of clock edges. It does not measure
external setup or hold time.

The [L64 mixed design](../../../../../crates/weird-agrv2k/tests/fixtures/fabric/l64-inputs),
[L64 sampled inputs](../../../../../crates/weird-agrv2k/tests/fixtures/fabric/l64-sampled)
and [L100 readback design](../../../../../crates/weird-agrv2k/tests/fixtures/fabric/l100-inputs)
include recorded synthesis. The engine lists the pins under `fixed_inputs`
in `ag32-fabric --capabilities`. A PCF assigns each scalar port to one pin.
Each receiver uses one transparent LUT so inputs with different routing
reach can feed shared logic. This adds a combinational delay and no cycles.

## Evidence for the input map

The packages use 79 distinct die sites. [Twelve vendor builds](../ag32-package-pads-2026-12-13/README.md)
give the pad coordinates and directions, routed netlists and compressed images.
Comparing the first 113 payload bytes with the [idle image](../ag32-large-top-outputs-2026-12-14/supra/L100-idle/image.bin.gz)
gives one changed bit per input. Matching ascending bit addresses to die sites
in perimeter order (left, bottom, right, top) predicts all 12 sets of changed
bits and agrees with 19 existing Q32 definitions. Some pads change direction
together in these controls. The later [binary input patterns](../ag32-package-enables-2026-12-14/README.md)
independently distinguish all 127 pin assignments and confirm this ordering.

Each row of [traces.json](traces.json) contains the pad x, y and slot, enable
byte and bit, graph InputMUX number, receiving tile x and y, RMUX number,
two selector indices, the control name and the reverse path. Each path starts
at an input of a placed LUT connected to the pad's combinational output.
The verifier reads the selector fields from that control image and walks
back toward the pad. Of 340 checked steps, 335 have an exact source in the
chip database and four have a unique relative source. For L100 PIN_59,
X1Y3 IMUX02 has two relative candidates. Only RMUX46 is active in the
remapped vendor build. This is the least certain step.

The top paths reach a named InputMUX. On the sides and bottom the last
known node is the first logic RMUX. The graph uses twice the pad slot as
the source wire number there. The source name consumes no configuration
bits. The compiler writes the observed first RMUX selectors, receiver
enable and companion park bits. The verifier compares those fields for
every active input in every project, checks the image CRC and routed net
ownership, and composes the placed LUT truth tables as XOR expressions
to check the logic for all input combinations. It also checks the pad
settings for all 281 input assignments in the vendor controls and compares
10,058 unused pad sites across the 145 projects with the idle image.

## Reproduce

Run the first command here to check the saved projects. Supply the path to
an unpacked compiler to rebuild them and compare every image byte. The
[negative cases](rejections.log) cover clock inputs, bidirectional and
tristate ports, repeated or invalid pins, and incomplete constraints.
The older output records predate fixed input support and retain their
original rejection logs.

```sh
python3 verify.py
python3 verify.py /path/to/ag32-fabric
python3 ../ag32-mixed-outputs-2026-12-14/rejections.py /path/to/ag32-fabric
```

These checks establish software behavior and consistency with the saved
controls. No L64 or L100 board was available for electrical or timing
measurements. Package clock inputs, dynamic output enables and bidirectional
pins remain outside this profile.

## Regression coverage

The release suite passed 1,244 parity tests and 34 end-to-end builds.
The optional database load check used the Q32 native-enable database
(497,082 pips). Import, round trip, synthetic placement and routing checks
used the L100 mixed input design and its 316,984-pip database. Both Q32
clock probes compiled. Clippy passed with warnings denied.

The [Q32 rebuild](wbig12.log) used the unchanged [12-lane RTL and request](../ag32-l48-left-outputs-2026-12-14/q32-wbig12)
with seed 3. It matched all 99,944 bytes of the [board-tested image](../ag32-read-policy-release-2026-12-10/managed/wbig12/fabric.bin).
The same local Apple Silicon build reproduced the 89 [output projects](../ag32-output-ring-2026-12-14/README.md).
That intermediate archive had SHA-256
`6f13586ceff64176801d5c18cfc30037fcc65f2b92accd52959c644b41460ed4`,
before the diagnostic adjustment and the fix for sampling inputs on L64 and L100.

The [final local Apple Silicon archive](archive.sha256) reproduced all
145 input images byte for byte with its bundled Yosys. It passed the 28
archive regression projects, including the three new input fixtures.
All 16 invalid requests failed without producing a fabric image. The
archive uses the existing version label and has not been published.
