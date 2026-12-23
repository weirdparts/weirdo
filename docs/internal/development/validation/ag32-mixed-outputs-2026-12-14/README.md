# Simultaneous top and left outputs on L64 and L100

The source compiler drives four more pins on each package. These pins bond
to the same four die pads as L48 pins 25–28. The new profile supports fixed
scalar outputs, including combinational signals from processor address bits.

| Target | Left pins | Top pins | Counter outputs |
| --- | --- | --- | --- |
| [L64](source/L64-mixed) | 33–36 | 14–17, 20–31 | 20 |
| [L100](source/L100-mixed) | 51–54 | 23–26, 29–48 | 28 |

Copy a project directory to a scratch location and run
`ag32-fabric build request.json` there. The mixed designs assign one
counter bit to each output. The reverse designs keep the RTL and reverse
the order of the pins in the PCF. The complement designs drive the value of
`mcu_haddr2` and its inverse on opposite ends of the left group.

## Route and bit checks

The [Supra package controls](../ag32-package-pads-2026-12-13/README.md)
place the eight leads at X0Y4 slots 0–3. The final two connections of each
output come from the [L48 route catalog](../ag32-l48-left-outputs-2026-12-14/README.md).
Each left output uses a dedicated driver in X14Y11. The router chooses the
path to the feeder. It can use an entire recorded L48 corridor when the
package assignment, driver, sink, signal, root and every edge agree.

| L64 | L100 | Slot | X4Y4 RMUX | X0Y4 RMUX | IOMUX |
| --- | --- | --- | --- | --- | --- |
| 33 | 51 | 0 | 20 | 30 | 00 |
| 34 | 52 | 1 | 79 | 06 | 01 |
| 35 | 53 | 2 | 13 | 18 | 02 |
| 36 | 54 | 3 | 26 | 00 | 03 |

Early mixed builds selected RMUX49 instead of RMUX26 for slot 3. That
connection came from an L48 output-enable path. The fixed-output graph now
excludes competing enable and input paths. Direct processor signals pass
through a LUT before the fixed driver so the placer can reach its input.

Each target has 27 retained builds. They cover all 15 nonempty subsets of
the four left pins, a reversed quartet, two full mixed orders, each pin
wired to the processor signal and its inverse separately, and a complementary
pair. In every image, the 372 I/O cells and 480 routing cells at X0Y4 match
the corresponding L48 reference. The verifier also compares all six park
bits per active lead with the package-specific Supra outputs. It checks the
remaining I/O bits against the vendor idle or processor-address control,
or the [full top bank](../ag32-top-bank-2026-12-14/README.md) for mixed builds.
Upstream logic and routing can differ from the vendor implementation.

## Repeat the checks

Run these commands here with Python 3 and the path to an unpacked compiler.
The first command uses only the checked-in files and Python standard library.

```sh
python3 verify.py
python3 verify.py /path/to/ag32-fabric
python3 seeds.py /path/to/ag32-fabric > /tmp/mixed-seeds.csv
python3 rejections.py /path/to/ag32-fabric
```

The [Apple Silicon package](archive.sha256) reproduced the 54 images byte
for byte. The [seed runs](seeds.csv) used seeds 1–10 separately for each
package and each mixed pin order. All 40 builds met 10 MHz and kept the
same pad settings. The timing estimates in that file come from the compiler.
The [16 rejected requests](rejections.log) produced no image with that
build. The current rejection script tests an unbound readback and an
unmapped tri-state pin because the [new engine](../ag32-package-enables-2026-12-14/README.md)
supports those directions on mapped pins.

The archive was built locally. No L64 or L100 board was available for
electrical tests. The Diretta uses the Q32 package and a different bond
map. No mixed-bank image was loaded on that board.

## Q32 regression

The same packaged engine rebuilt the [original 12-lane project](../ag32-l48-left-outputs-2026-12-14/q32-wbig12)
using seed 3. The [result](q32-wbig12/build.log) matched all 99,944 bytes
of the [board-tested image](../ag32-read-policy-release-2026-12-10/managed/wbig12/fabric.bin).
The parallel updates and single-cycle sum readout are unchanged. This run
compared files and left the board untouched.
