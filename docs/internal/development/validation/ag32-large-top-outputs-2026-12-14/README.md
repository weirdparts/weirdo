# Top-edge fabric outputs on AGRV2KL64 and AGRV2KL100

The normal `ag32-fabric build` command accepts two scalar outputs on each
larger package. Assign one or both in the PCF. The bond map translates each
lead to a die pad. After routing, the bitstream writer checks the pad owner,
signal and final two routing connections before enabling the output.

| Die pad | L64 lead | L100 lead | Diretta Q32 lead | Routed feeder |
| --- | --- | --- | --- | --- |
| X19Y13 slot 0 | 22 | 31 | 13 | X19Y9 RMUX55 through X19Y13 RMUX08 |
| X19Y13 slot 1 | 21 | 30 | 12 | X19Y9 RMUX19 through X19Y13 RMUX24 |

Copy [the L64 counter](source/L64-both/) or [the L100 counter](source/L100-both/)
to a scratch directory. From that directory run `ag32-fabric build request.json`.
Both projects use a 10 MHz clock. The first output divides it by two, the second
by four. The compiler lists the package pin numbers under `top_outputs` in
`--capabilities`.

## What the vendor images show

Supra 2026.03.b0 built an idle bank, each pin alone and both pins together on
each package. All runs used package pin names, seed 666 and name-priority
constraints. The final routed netlists identify the requested lead, X/Y/Z and
enabled output driver. Switching on one output clears four park bits on the
neighbouring X18Y13 configuration tile. It leaves the other pad parked.
The source encoder previously lacked two of these clears on a neutral package
frame.

Four further single-pin vendor controls changed the counter RTL to obtain the
same final feeder as the source router. Each registered single-pin source
image matches its corresponding vendor control on all 9,506 mapped I/O bits
and all 113 pad-control bytes. Two additional vendor builds used independently enabled counters and placed
both feeders on the same wires as the source router. Every registered pair
matches its vendor pair directly on all 9,506 bits and 113 bytes. As a further
check the verifier combines the two single-pin changes and checks the result
against the dual-output control. For combinational designs it uses the
measured unclocked baseline. This gives the expected values of all
9,506 fields for each of 14 source builds. The builds cover each pin alone,
both together, swapped constraints, seed 7, the default packing options, and
complementary processor address outputs. The script also evaluates the two
routed combinational functions. [Source builds](source/) and [Supra controls](supra/)

Both packages refused inputs, dynamic output enables, missing constraints,
unknown leads, repeated assignments, unbound ports and pins copied from the
other package. The scope of this profile is fixed-direction scalar outputs
at the listed pads. [Rejected requests and diagnostics](refusals/)

## Bench measurements

The Diretta Q32 bonds out the same die pads on pins 13 and 12. We checked each
registered pair and swapped design in the Q32 routing graph and encoded it
with Q32 pad settings. Each larger-package image differs from its Q32 control
in just three payload bits. All three are in the X22Y4 clock-mux settings
previously exercised on this board. The CRC changes with the payload.
[Earlier clock controls](../ag32-evidence/ag32-pad-free-packages-2026-12-13.sha256)

We then loaded the exact four L64 and L100 compiler images into Diretta SRAM.
A Logic Pro 8 sampled all eight digital channels at 100 MS/s. Channel 3
observed lead 13 and channel 6 observed lead 12. The frequencies exchanged
channels after the PCF swap on both targets.

| Compiler target and PCF | Q32 lead 13 | Q32 lead 12 |
| --- | ---: | ---: |
| L64, original | 5.000105 MHz | 2.500053 MHz |
| L100, original | 5.000105 MHz | 2.500053 MHz |
| L64, swapped | 2.500053 MHz | 5.000105 MHz |
| L100, swapped | 2.500053 MHz | 5.000106 MHz |

Every complete high pulse, low pulse and rising-edge period was within one
10 ns analyzer sample of its nominal duration. The build-specific captures and SRAM load logs are in [diretta](diretta/).
The new Apple Silicon archive rebuilt the original-cycle `wbig12` image from
its previous seed-3 request with SHA-256
`52363c2eca47f36c84e64c40223fb3c0fdadbafa5d7e22f41e3a01862ce4a3ff`.
Restoring that application reproduced all ten 1,000-update
UART rounds. The same package also reproduced the [100 MHz `wlm` image](../ag32-repairs-2026-12-08/README.md) byte for byte. Its limiting timing estimate was 106.86 MHz.
Physical measurements of the L64 and L100 package leads still
require those boards. Firmware runtimes and boot paths are outside this change.

## Packaged compilers

All four local archives rebuilt the five larger-package regression projects with
identical image hashes. We ran the macOS binaries on Apple Silicon, using
Rosetta for x86-64, and the Linux binaries in Ubuntu 24.04 containers for
ARM64 and x86-64. The Apple Silicon package also passed all 17 archive tests,
reproduced the 14 source images and rejected the 14 invalid requests. The
published r2 release predates these builds. [Local archive and image hashes](packages.json)

## Reproduce the checks

Run `python3 verify.py` in this directory. It reads the compressed Saleae CSVs,
recomputes image CRCs, checks the source routes and pad fields against Supra,
and compares the restored UART data with the original twelve-lane record.

To reproduce a vendor control, copy its `top.v` and `pads.asf` to an empty
directory and run the following with Supra 2026.03.b0. Use `AGRV2KL100` for
an L100 control.

```sh
af --setup --design top --top_module top --device AGRV2KL64 --verilog top.v
cat pads.asf >> top.asf
yosys -c af_map.tcl top.v
af --batch --mode NATIVE --seed 666 -X 'set db_io_name_priority true'
```
