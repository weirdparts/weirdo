# AG32 fabric toolchain for Diretta

The fabric toolchain is `ag32-fabric`: the synthesis driver, placer, router, timing analysis and bitstream generator in `crates/weird-agrv2k`, and the device data they read in `crates/weird-agrv2k/data`. They are released together, by date (`weird_agrv2k::VERSION`). Yosys is linked in (see [Releases](#releases)). How the Rust stages were checked against the original flow, and how fast they are, is in [rust-toolchain.md](rust-toolchain.md). What is left to support is in [roadmap.md](roadmap.md).

Use the [AGRV2K device catalog](../../../../../devices/agrv2k/README.md) to find a table, trace a routing decision to the original CSV rows, or check new evidence with `weirdo chipdb validate`.

To replay historical measurements, [restore the campaign outputs](../../validation/ag32-evidence/README.md) before running the original checks.

## Origin of the data

The data started as the `agamemnon/` package of [AGaMEMnon](https://github.com/bbenchoff/AGaMEMnon) `065f7fd716f54ba8e4b9099f45169df03f4e7be2` (v0.5.0, MIT; notice in `data/NOTICE`), cut down to the files the toolchain reads, with this package's additions. AGaMEMnon's release scope is the 48-pin package; the QFN-32 `AGRV2KQ32` had a bond map but routed nothing until the work below. Those additions were first a patch to AGaMEMnon's Python and C++; the rules are now in the Rust stages and the tables in `data/`. Edit the data in place; there is no upstream to rebase on.

Upstream refused Q32 physical I/O because two independent checks compared physical-I/O flags against the L48 special-route catalog without considering the selected device; both checks now use the same L48-conditioned predicate.

Q32 has its own pad state. The upstream base frame is the 48-pin package's and leaves pins 8 and 9 of this package driven high, which defeats any input on them and loads whatever is connected. Bit generation rewrites the park bits, pad direction and preamble pad cells from a rule taken from 34 AGM Supra images. The input wire for a top-edge pad is now chosen by pad tile, not by a 48-pin pin name. It also writes each output pad's data select and adds what the open model lacked for the pins the 48-pin package does not share: pad bels, the vendor's last routing hop for outputs and first hop for inputs, and raw-bit handling for pin 26 in the corner tile. Every header I/O pin (1, 5, 7 to 14, 18, 19, 26 to 29, 31) is usable as a plain input or a plain output; bidirectional pads and pins off the headers are refused. Pins 26, 27 and 28 are JTAG out of reset and need `SWJ_CNTL` (`0x03000014`) written `0x1c` first. The routing graph is emitted again whenever the data changes. Measurements, the pad rule and every added hop are in `validation/ag32-diretta-2026-11-26.md`.

The processor lanes this package can route are listed in the Q32 lane table (`q32` module), each with the fabric wire the processor drives or reads and its first hops, taken from AGM Supra builds: the UARTs, SPI (with SPI0's quad lines), I2C, CAN, GPIO1 to GPIO3, interrupts, the analog blocks, the DMA handshake, the processor's AHB slave port (so fabric logic can master the bus) and MAC0's RMII lines. Input-only lane cells carry `keep` in `data/synth/prims.v`. The placer bridges the outputs of the newer lanes through a LUT at the nearest slice they reach, and the 48-pin package's fixed AHB-master and DMA endpoint checks are skipped on this package.

Build Q32 with strict routing, the toolchain's default: no `--research-unsafe`. The toolchain admits `AGRV2KQ32` to the strict policy, which upstream reserves for the 48-pin package's pad data. Strict routes only over edges whose encoding was seen in a vendor image; on the board, 80 of 80 placements of two test designs were correct. `--research-unsafe` also admits extrapolated edges, and about a third of placements then had a wrong output. If a design needs it, add `--require-clean-selectors` and pass `q32-edge-blacklist.txt` with `AGRV2K_EDGE_BLACKLIST_FILE`, which brought that to a few percent. The validation note has the rounds.

The toolchain adds UART0 of the processor for Q32 as two cells, `MCU_UART0_TXD` and `MCU_UART0_RXD`, that route to any pad; `firmware/ag32-diretta-uart` puts them on the header's U0_TX and U0_RX pins (package pins 20 and 21, added to the pad tables). An image that feeds the processor from the fabric must contain clocked logic, or the processor never sees the input change; see the validation note.

The other processor lanes work the same way: `MCU_UART1_TXD` to `MCU_UART4_RXD`, `MCU_UART0_CTS` to `MCU_UART4_RTS` (flow control), `MCU_SPI0_*` and `MCU_SPI1_*` (`SCK`, `CSN`, `MOSI`, `MISO`), `MCU_I2C0_*` and `MCU_I2C1_*` (`SCL_OUT`, `SCL_OE`, `SCL_IN` and the same for `SDA`), `MCU_CAN0_TX` and `MCU_CAN0_RX`, the fabric interrupt lines `MCU_IRQ0` to `MCU_IRQ3`, the external interrupt lines `MCU_EXT_INT0` to `MCU_EXT_INT7` (through `X4Y5_BBMUXS01`..`08`), and the processor's GPIO1 to GPIO3 lanes `MCU_GPIO1_OUT0` to `MCU_GPIO3_IN3` (bits 0 to 7 of GPIO1 and GPIO2, 0 to 3 of GPIO3), which carry GPTIMER0 to GPTIMER4's channels. Each lane's first hop carries the vendor's selector bits. The input lanes' approach hops (also for the UART1 to UART4 and CAN0 receive lanes) and west boundary-mux codewords are vendor-witnessed tuples in the `q32` module, and boundary muxes are idled in the vendor's groups rather than per tile. GPIO1 output 5's only vendor exit reaches the second and fourth LUT inputs, so the pad-isolation pass puts that lane's pad buffer on the second input. The placer's check that locks the 48-pin package's I2C corridors is skipped on Q32, so both I2C controllers can be used together; that change is in the placer.

The analog blocks on the right edge, DAC0 (X22Y11, output pin IO11), DAC1 (X22Y12, IO12), ADC0, ADC1 and ADC2 (X22Y7 to X22Y9) and CMP0 (X22Y10), are driven through lane cells named `MCU_<block>_<input>` (for example `MCU_DAC0_DIN9`, `MCU_ADC0_SCLK`, `MCU_CMP0_IMSEL1_2`), listed with their wires in the analog block table. Inputs end on the block's boundary muxes. `BBMUXW` inputs come from the twelve RMUXes of the tile to the west, with the same codewords in every tile. `BBMUXE` inputs (a DAC's `stop`, the comparator's hysteresis, mode and stop) come through a slice output of that tile, which passes RMUX 6k + 4 with no configuration bit, so bitgen does not require a slice to own those outputs. A DAC's output stays at 0 V unless `stop` is driven low. Outputs (`MCU_ADC0_DB0` to `MCU_ADC0_DB11`, `MCU_ADC0_EOC`, `MCU_CMP0_OUT1`, `MCU_CMP0_OUT2`) start on the block's InputMUXes, each of which takes one of a pair of outputs by a select bit that bitgen writes; ADC0's end of conversion starts on `X21Y7_BufMUX00`. Lane cells are placed at their block's tile, so the placer keeps their logic near it.

`tools/ag32_vendor_route.py` reads the routing and selector bits out of an AGM Supra build, for checking a hop against the vendor. It needs your own Supra install and stores nothing from it.

The strict graph lacked about a quarter of the logic-fabric hops AGM Supra routes with, which capped strict designs at about 500 of 2,112 slices while Supra routed the same logic at 69% with no overflow. `data/engine/q32_vendor_hops.csv` adds those hops for Q32, each with the selector bits Supra wrote for it at that exact position: the vendor-hop loader puts them in the graph and bitgen writes that codeword (provenance `vendor-exact-position-observation`). The table has 163,475 hops. 100,812 come from `tools/ag32_vendor_hops.py`: 50,695 that Supra used in about 440 builds, and 50,117 copies of those within the tiles where Supra used them. A hop is kept only if every build that used it wrote the same codeword, no other source of its destination has that codeword, it is not on the refused-pip list, it does not end in the x = 13 column and it is not a withdrawn translation. The other 62,663 come from `tools/ag32_vendor_oracle.py`, which asks Supra directly: its LOAD flow takes any path in `route.tx` unchecked, and its bitgen writes selector bits only for hops in its own graph, with the exact codeword, so a chain of candidate hops reads back as the set that exists. Asked this way, Supra confirmed every logic-tile hop of the strict graph and of the observed table (395,000 hops), agreed with AGaMEMnon's clean codeword on 380,437 of 380,440 hops (the 3 others end in the pad ring, read at first with the logic-tile layout), and named the rest. Pad-ring RMUX fields are eight to a group: 7 bits wide in the side columns, and 6 bits wide in the top and bottom rows, whose fields sit in the tile to the west; read that way, 732 ring hops are added and every ring hop AGaMEMnon knew reads back with its codeword. 6,684 of them end in the x = 13 column, where Supra's bits agreed with AGaMEMnon's BRAM-tile codewords on all 8,184 hops both knew; bitgen takes the vendor codeword there when AGaMEMnon has none. A hop's codeword depends only on its destination, source and offset, but long tracks are cut off near the array edges and the x = 13 column, where the same mux input selects a differently named track. Pattern copies outside the tiles where Supra used or confirmed them shorted nets onto the wrong track on silicon. Q32 also leaves the refused pips (`chipdb/congestion_marginal_edges.csv`) out of the graph instead of throwing away finished routes that used them, except hops with the vendor's own codeword.

Native clock enables use the same oracle. `data/engine/q32_control_edges.csv` adds 12,241 logic-tile hops into a tile's four CtrlMUX selectors and from those onto its two TileClkEnMUX lines, each with the codeword Supra wrote (`tools/ag32_vendor_oracle.py controls`). Supra agreed with all 959 control codewords AGaMEMnon already had. Q32 builds load the table beside `tile_control_edges.csv`; other packages keep their pinned graphs. The Q32 loops that add pad and processor-lane pips also consult the edge blacklist now.

Most RMUX and IMUX pips of the strict graph carry a worst-case fallback delay of 1.175 ns, which made the timing analysis about three times slower than silicon: a 24-bit counter it timed at 34 MHz ran correctly at 100 MHz. The toolchain adds `AGRV2K_TIMING_FAMILY_NS`, one flat delay per pip family, and the build sets it to the toolchain's ring-oscillator fit derated by 0.85 (RMUX 0.33, IMUX 0.22, OMUX 0.035 ns). Designs then time at 0.6 to 0.85 of the highest rate they ran at on the board.

The toolchain adds a second global clock, line 1, driven by PLL output 3. The request's `core_instances` lists top-level instances whose registers run on it; synthesis tags those registers (`agrv2k_clock_domain`), placement keeps tagged and untagged registers out of the same tile, and bitstream generation selects line 1 (CFG_SEAMMUX 1 instead of 5) for the tagged tiles, sets the line's two clock-control bits, and enables output 3. `timing_mhz` gives line 1's rate. The PLL oscillator rate must be an integer multiple of both the system and core clocks; output 3 can be faster than the system clock. The build times the fabric at the core rate and adjusts setup on system-clock registers by the difference of the two periods, so paths into them retain one system clock. weirdo sets both for `core_mhz`. A block RAM in those instances is tagged too, and its tile selects line 1 the same way (CFG_SEAMMUX 1 at X13Y4).

The processor's bus lanes have no clock pin, so the timing analysis used to end at them. With `AGRV2K_LANE_NS` set (the build sets `IN=0.9,OUT=-0.6,MASTER_IN=-0.65,MASTER_OUT=-0.6`), each lane cell gets an unconnected `TCLK` port and a `timing_clock_net` attribute naming the system clock, and the timing analysis takes a clock port's net from that attribute: a lane into the fabric launches `IN` ns after the fabric edge, and a lane out of it must arrive `OUT` ns before it (`MASTER_*` for the bus-master port's lanes). Placement and routing then treat these paths like any other, and the ports are removed before the routed design is written. After routing the build checks every path from a lane into a system-clock register and from a system-clock register or lane into a lane against one system clock, prints `Max frequency for clock 'clk (processor lanes)'`, and fails if any misses (`AGRV2K_LANE_CHECK=report` only prints it). Lanes marked `agrv2k_lane_held` (the write data, which the processor holds until the bridge answers) and lanes fed straight from a register on line 1 are left out. The numbers come from AGM Supra's model (1.68 ns both ways) and board sweeps of lane paths lengthened by LUT chains, which failed 1.3 to 2.9 ns later than that model predicted; the defaults keep 0.5 ns of that. The HREADYOUT and HRESP drivers are placed by distance to their lane, like the read-data drivers, instead of anywhere that reaches it.

The toolchain does not claim Q32 electrical or package-wide timing qualification. The accepted blink image reports 41 conflict-free physical-observation pips and one unanimous-relative-observation pip in its claim sidecar.

`weirdo` builds the fabric for projects that list fabric cores: it writes the design and a JSON request into `target/weirdo/<env>/fabric-<hash>/` and runs `ag32-fabric build` on it. The request carries every setting as a typed field (sources, constraints, device, clocks, pull-ups, mapping and placement settings; see `crates/weird-agrv2k/src/build/request.rs`); everything a project configures lives in `weird.toml`. For a `usb0` core it builds at `sysclk_mhz = 20` with `usb_divider = 5`, which adds the 60 MHz USB clock (VCO / 5) and the D+ and D- pad bits to the image. Inside the engine, options are named `AGRV2K_*`.

## Releases

A project's `[toolchain] version` pins one weirdo toolchain release, a manifest in `crates/weirdo/src/toolchain/` that names every downloaded artifact with its SHA-256. From 2026.12.07 it includes, per host, `ag32-fabric` and `ag32-openocd`. A newer weirdo keeps every older manifest, so a project builds with the fabric toolchain it pinned until its `version` changes.

`ag32-fabric` carries Yosys 0.71, built by `toolchains/yosys/build.sh` with ABC, Tcl and zlib as static libraries and linked in (the `yosys` feature of `weird-agrv2k`). Synthesis runs it as `ag32-fabric yosys`, a separate process per run, because Yosys keeps global state and the placement seeds build in parallel; its data is the release's `share/yosys` and `share/tcl8.6`. The four test designs build to the same images as with Homebrew's Yosys 0.71, on macOS and on Linux.

`ag32-openocd` is OpenOCD built by `toolchains/ag32-openocd/build.sh`: OpenOCD change 9590 (RISC-V debug module access through an ADIv5 DAP) with our patch and statically linked libusb and hidapi. Its release carries the exact source.

Both build scripts are reproducible: two builds of the same commit for the same host give byte-identical archives (no build paths, fixed file dates and owners, and on macOS a fixed code-signing identifier). Linux archives are built by zig 0.17.1 and cargo-zigbuild 0.24.1, the versions the workflows install; the Yosys build also needs CMake, Bison, Flex and GNU m4. Reproducible means on the same kind of build machine: a Linux archive built on macOS works the same as one built on Linux but is not byte-identical to it (configure scripts see a cross build on one and a native build on the other), so a manifest pins the hashes of the archives actually published. The archives are GitHub release assets of this repository; while it is private, weirdo downloads them through the GitHub API with the token in `GH_TOKEN` or `GITHUB_TOKEN`, or the GitHub CLI's (`gh auth login`).

To release a new `ag32-fabric` (or `ag32-openocd`, with `toolchains/ag32-openocd/VERSION`):

1. Set `weird_agrv2k::VERSION` to the date and commit.
2. Push the tag `ag32-fabric-<date>`. The `AG32 fabric toolchain` workflow builds `scripts/package-ag32-fabric.sh` for every host and publishes `ag32-fabric-<date>-<host>.tar.xz` with its `.sha256`.
3. Add a toolchain release manifest naming those archives and hashes, and register it in `crates/weirdo/src/toolchain/mod.rs`.

To build with an unreleased toolchain, such as `main` or a local change, set `WEIRDO_AG32_FABRIC` to `crates/weird-agrv2k` of a checkout (weirdo compiles it with the release's Cargo, without Yosys linked in, and synthesis runs the Yosys of the pinned release's `ag32-fabric`, named to the engine by `AG32_FABRIC_YOSYS`; with neither, it uses the `yosys` on `PATH`) or to an unpacked release. `WEIRDO_AG32_OPENOCD` and `WEIRDO_AG32_PROBE_CFG` replace the OpenOCD executable and the probe configuration; the default configuration, `ag32/agrv2k.cfg` on OpenOCD's script path, is for a CMSIS-DAP probe, and `ag32/agrv2k-tigard.cfg` is for a Tigard.

Release 2026.12.08 packages the current PWM core, clock, timing and pad
settings, `scope` and placement fixes. A project pinned to 2026.12.08 uses these
without a source override. The
[follow-up record](../../validation/ag32-repairs-2026-12-08/README.md) covers the
three recovered dense seeds, the 100 MHz streamer and release qualification.
The original [placement record](../../validation/ag32-placement-2026-12-08/README.md)
retains the 45-design paired measurement. Build logs include time by phase;
timing-allowed builds try every seed and retain the closest result when none
meets its target.

Release 2026.12.08-r1 also integrates the twelve-lane placement flow into normal
builds. Near-capacity dense Q32 designs receive connectivity partitioning and
smaller native-enable groups automatically. The
[CLI and package record](../../validation/ag32-cli-2026-12-08/README.md) includes
the fresh managed download, synthesis and board checks. Earlier pins remain
unchanged.

## Layout of a build

`ag32-fabric build` writes `layout.json` beside `fabric.bin`: the place of each
cell, the route of each net, and the delay and slack of each connection.
[`layout.rs`](../../../../../crates/weird-agrv2k/src/layout.rs) describes the format.

Release 2026.12.10-r2 doesn't write it. `weirdo` then keeps the routed netlist and
reads the layout from that. It links each `seed-N/tmp` to a directory of its own,
so the engine's cleanup removes only the link, and sets `AG32_FABRIC_REPLAY_DIR`
for the options of the attempt. The code is in
`crates/weirdo/src/backends/ag32/layout.rs`. Remove it once the pinned release
writes `layout.json`.

`tests/fabric_builds.rs` checks that both ways give the same time to spare.

## Bring-up records

`firmware/ag32-diretta`, `ag32-diretta-bus`, `ag32-diretta-uart` and `ag32-diretta-flash` are the examples used to bring the package up, before weirdo built fabrics. Their scripts drive an AGaMEMnon checkout and are kept as the record behind the validation notes; weirdo projects replace them. They never write option bytes. On an unmodified v0 board BOOT0 floats high and the chip never runs flash; on a reworked one the UART loader is unreachable, because BOOT0 is not on a header.
