# L48 left-edge fabric outputs

The compiler can drive AGRV2KL48 pins 25, 26, 27 and 28 through their four
catalogued routes. A PCF selects the package pins. The compiler places a
dedicated driver at X14Y11 and checks the routed wires again before writing
the image. The placer had previously completed these routes, but the
bitstream writer rejected every enabled L48 left-edge profile.

For a working project, copy `source/mask-15` into a scratch directory, change
into it, and run `ag32-fabric build request.json`. The four counter bits appear
on pins 25 through 28. Each other `mask-*` directory is a complete build for
one subset of the pins. The package reports these pins in `--capabilities`.

## What was checked

The Apple Silicon archive built all 15 nonempty subsets from Verilog with
bundled Yosys. For each build AGaMEMnon generated its release-strict physical
device database, validated the saved route and independently emitted the same
99,944 bytes. A different placement seed and a build using the normal default
options produced distinct four-output images and passed the same comparison.
A registered PIN_16 output also passed on the top edge.

The fixed driver slice cannot directly receive the processor address signal
used in the combinational controls. The compiler places an intermediate LUT
between the hard endpoint and the fixed pad driver, preserving cycle timing.
Eight builds cover a wire and an inverter on each pin. A ninth drives both
polarities at once. The verifier evaluates the routed LUT truth tables for
both address values and all possible values on unused inputs. All 27 source
builds passed the independent full-image comparison.

The post-route check binds the selected physical graph and its BEL endpoints,
then derives the owner from the slice and pad connections. It checks the
driver token, the exact source root and every PIP in that lane. The tests
also exercise a missing PIP, a foreign root, conflicting placements, a
changed token, an incorrect driver direction and an extra consumer. Ordinary
source designs keep the pad driver single-consumer. One archived, hash-bound
L48 image also has four known observation taps. Re-emitting that route with
the selected physical graph reproduced its recorded SHA-256
`b9e4cdfbdd7377ac564b257639e9508f610f92c6d0c6efe3c18519d250ce8dd0`.

| L48 pin | Pad X/Y/Z | Driver slice X/Y/Z | Last routing mux |
| --- | --- | --- | --- |
| 25 | 0/4/0 | 14/11/4 | RMUX30 |
| 26 | 0/4/1 | 14/11/5 | RMUX06 |
| 27 | 0/4/2 | 14/11/6 | RMUX18 |
| 28 | 0/4/3 | 14/11/7 | RMUX00 |

Supra 2026.03.b0 built six controls at seed 666 with zero errors. These cover
the idle bank, each output alone, and all four outputs together. The final
routed netlists put each output on the requested pad with its driver enabled.
All 16 park/unpark bits in the four selector banks agreed with the source
compiler for each matching case. Supra placed its driving logic differently
and selected different feeder wires. The whole-image comparisons above use
AGaMEMnon as the reference.

The L48 results cover software routing and encoding. Physical measurements
still require an L48 board.

## Host packages and Q32 control

Each of the four local archives built four projects using its bundled Yosys.
The L48 quad and complementary outputs and the L64 and L100 internal-fabric
fixtures produced the same expected hashes on every host. The Apple Silicon
build ran natively and the Intel Mac build ran under Rosetta. Both Linux
archives targeted glibc 2.28 and ran in Ubuntu 24.04 containers of the
corresponding architecture. The Apple Silicon package also passed the full
15-project archive smoke suite. [Archive and image hashes](packages.json)

These archives were built from the PR source. The hosted r2 release predates
the L48 output change.

The same Apple Silicon compiler rebuilt the [original Q32
`wbig12` RTL](../ag32-read-policy-release-2026-12-10/managed/wbig12/top.v)
at 10 MHz with placement seed 3. The 99,944-byte image matched the previously
qualified image byte for byte, preserving the parallel lane updates and sum
readout timing. We loaded the rebuild into Diretta SRAM. All ten rounds of
1,000 updates matched their expected checksums with zero errors. Restoring
the previous application produced the same ten UART records.
[Build, load and readback records](q32-wbig12/)

## Reproduce the comparisons

Run `python3 verify.py` here for the retained image CRCs, source routes, pad
bits and final vendor locations. With AGaMEMnon commit
`065f7fd716f54ba8e4b9099f45169df03f4e7be2` on `PYTHONPATH`, run
`python3 reference.py` to generate a fresh physical device database and
rebuild every reference image. The script translates the Rust port's
attribute and option prefixes when passing a checkpoint to the Python
engine. It also decodes the original compressed Supra files.

To rebuild a vendor control, copy its `top.v` and `pads.asf` into an empty
directory with the licensed Supra tools on PATH and run the following.

```sh
af --setup --design top --top_module top --device AGRV2KL48 --verilog top.v
cat pads.asf >> top.asf
yosys -c af_map.tcl top.v
af --batch --mode NATIVE --seed 666 -X 'set db_io_name_priority true'
```
