# Internal fabric on AGRV2KL64 and AGRV2KL100

The packaged Apple Silicon compiler built ten designs from Verilog through
bitstream generation. For every build, all 9,506 mapped I/O bits and the first
113 bytes of pad configuration agreed with the corresponding Supra image.
Both package targets use the recovered neutral settings for unused user pads.
A registered design enables the HSE input. Using the separate PLL output for
a core also changes selector 9 of CFG_IOMUX3 at X22Y4.

| Source build, repeated on each package | Clock | Supra comparison |
| --- | --- | --- |
| XOR of two processor address bits | Combinational | XOR |
| Address-controlled multiplexer | Combinational | Select |
| Four-bit counter with processor readback | 10 MHz processor clock | Shared |
| Two counters with processor readback | 10 MHz processor and 20 MHz core | HSE with PLL output 3 |
| Four-bit counter with comment-only PCF | 10 MHz processor clock | Shared, identical source image to the counter without a PCF |

Supra 2026.03.b0 finished the four registered reference builds with zero errors.
The four combinational builds produced routed netlists and images, but the
vendor batch log for each reports two errors. Their images provide comparisons
for unused pads only. As an independent check, each combinational source image
also agrees with the error-free shared-clock Supra run on all 113 pad bytes
and 9,505 of the 9,506 I/O bits. Only the HSE input enable differs, as it
should for an unclocked fabric. Source and vendor logic placements may differ. The tests
compare the selected I/O fields and independently verify the image CRCs.

For both packages the CLI refused an external top port, an explicit I/O cell,
a PCF pin assignment, a requested pull-up, a USB divider and an external pin
clock. The source targets cover designs with no user package pins. No L64 or
L100 board was available for electrical, clock-frequency or firmware testing.

## Reproduce

Copy a directory under `source` to a scratch directory, change into it, and
run `ag32-fabric build request.json` with a package that lists both parts in
`ag32-fabric --capabilities`. Each request uses the current directory. The
archive smoke test also builds the L64 shared-clock and L100 split-clock
regressions from Verilog and checks their entire image digests. All thirteen
archive smoke builds passed. The local Apple Silicon archive for this
comparison has SHA-256 `88b5a59c4f038b7a48554b516678dba265c20fc87f4befa068d6c59c8f285db7`.
It uses the existing package version string. The hosted release predates this
change.

With Supra 2026.03.b0, copy the chosen vendor `top.v` to an empty directory.
Use the corresponding package name and run the following commands. Omit the
final `-X` argument and its value for the combinational builds.

```sh
af --setup --design top --top_module top --device AGRV2KL64 --verilog top.v
yosys -c af_map.tcl top.v
af --batch --mode NATIVE --seed 666 -X 'set db_io_name_priority true'
```

Run `python3 verify.py` from this directory to check the retained images,
raw batch logs, refusal records and board captures. The vendor folders retain
both the original LZW image and its expanded contents in gzip format. The
Rust integration tests decode the original Supra L64 shared-clock and L100
split-clock files directly and compare them with freshly built source images.

## L100 pin 73

The package metadata advertises 79 user pins and the bond map contains 78.
Four more Supra builds used the same inverter and changed only its pin
constraints. The controls put PIN_72 at X0Y1Z4 in both directions. For
PIN_73, both logs report `Unrecognized IO pin PIN_73` and substitute PIN_77.
Both final routed netlists put the affected port at X1Y0Z1, the location of
PIN_77. The other port stayed at PIN_76 in all four builds. This checks
whether Supra accepts that pin name. Electrical connectivity of lead 73 on
an actual chip remains unverified.

Each control batch also logged two provisional location errors during import.
Requesting PIN_73 added a third error. To reproduce, run the registered-case
Supra commands above for L100 and append the case's `pads.asf` to `top.asf`
immediately after setup. No pin entry was added to the engine.

## Diretta Q32 control

The Q32 ran its original-cycle twelve-lane `wbig12` image, then a copy with
the five selected X22Y4 I/O selector bits set to the values in the Supra
L64 split-clock control. Four bits changed, plus the image CRC. Each image
passed ten rounds of 1,000 parallel updates. Restoring the original Q32
image passed ten more rounds. The `diretta` directory contains both tested
images, SRAM loader logs and all three UART captures.
