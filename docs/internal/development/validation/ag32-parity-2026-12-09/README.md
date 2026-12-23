# PLL and RAM qualification on Diretta

The bench has the Diretta v0 Q32, Tigard, Saleae Logic Pro 8 and Nordic power
analyzer. There are no L48/L64/L100 boards or fast oscilloscope. Package-wide,
slew, drive-strength and process/voltage/temperature qualification remain pending.

## PLL post-divider

Two Supra builds of the same source differ only in `VCO_POST_DIV`. Their decoded
images differ at byte 152, mask `0x04`, and the four checksum bytes. A set bit
selects the below-600 MHz oscillator regime. Clearing it selects the high regime.
Independent 177 and 199 MHz vendor builds match all thirty emitted PLL-chain
bytes, not only the new control bit. Source and image digests are in
[manifest.json](manifest.json).

The source CLI builds and SRAM-loads both rates. Each passed ten fabric/CPU
counter comparisons and one million processor-to-fabric write/read checks.
[clock-board.log](clock-board.log) retains the console results. These probes
explicitly allow timing failure: the 32-bit counter misses the conservative
worst-corner model. Passing this board at room temperature does not change that
model or establish operation across corners.

A four-bit fabric counter drives IO14, analyzer channel 4. The Logic Pro 8 sampled
at 250 MS/s. The divided output gives 177.003741 and 199.004173 MHz, about 21 ppm
above nominal. [rates.json](rates.json) has the full-capture edge counts and
frequency calculations. The first 20,000 transitions from each capture are in
`rate177-edges.csv.gz` and `rate199-edges.csv.gz`; the manifest identifies the complete
compressed captures retained on the bench. Both readouts use the same crystal.

The PLL model still refuses divider bypass and unsupported reference clocks.
The CLI retains the 248 MHz system limit and 200 MHz processor-bus limit.

## Independent-address RAM

The failing 512 by 8 simple dual-port design retained all thirty-two generated
write-data isolation buffers, although only nine outputs had consumers. The
unused lane 17 buffer occupied an ingress corridor that the RAM needed. All
placement/routing retries failed on that lane.

Generated buffers now carry `agrv2k_bus_buffer`. After synthesis, the front end
discards a marked LUT only if its output has no consumer or top-level output and
it has no explicit BEL. Live buffers and ordinary user `keep` cells remain.
Removing 23 unused buffers allows the design to route through the normal CLI.

The initial shared-address and independent-address probes each passed 51,200
comparisons. Their original byte pattern repeated after 256 addresses. Stronger
probes now walk each address bit and each data bit, covering all 512 addresses.
Both passed 87,040 comparisons. During independent reads, the write address is
`read_address ^ 511`, so accidentally sharing the address fails. The original
logs retain their original counts; `ram-board-strong.log` records the stronger
run, whose old wrapper still printed the original count in its last line.

## Two-array RAM

The later [512 x 16 composition record](../ag32-ram16-2026-12-10/README.md)
qualifies shared-address words built from two explicit byte arrays. It adds
one-cycle read checks without widening the native data-port admission below.

A normal release-strict CLI build now routes 1024 by 8 RAM through two distinct
arrays, Y4 and Y3. The packer assigns the array BEL before reserving ingress,
and the typed clock graph owns each array's input branch. The graph excludes
unqualified Y1/Y2 read paths, implicit unplaced slice transits and unencoded
BBMUXW exit shortcuts. Normal qualified processor exits carry the readout.
Bit emission reports zero unmapped and zero predicted pips.

`multi-normal-board.log` records 184,320 full-depth comparisons using ten address
walking patterns and eight data basis patterns, repeated ten times. A separate
RTL self-test reads one address each clock, compares against the preceding
address, and crosses the bank boundary continuously. `ram-cycle-board.log`
records 10,003,351 comparisons with zero errors and the expected one-cycle read
latency. The read bridges are combinational; this change adds no readout clocks.

The admitted profile is Q32, HSE 8 MHz, one 10 MHz clock, exactly two x18 Port-A
byte memories at Y4/Y3, constant enables, inactive Port B and zero initialization.
`bram_multisite::validate` checks the inferred design and checks it independently
before emission. Negative tests cover wider data, other clocks, live Port B,
dynamic enables, other sites, duplicated sites and unresolved constants.
The release policy admits the constrained composition through
`AGRV2K_BRAM_MULTISITE`; unrestricted `AGRV2K_BRAM_SITE_READ_PATHS` stays
experimental. This record is the source qualification and bounded implementation
review for that claim, not an independent external review. Other RAM shapes and
clock rates require their own qualification.

## Reproduction

Each `*-project.tar.gz` preserves the project's manifests, board snapshot,
firmware and RTL, excluding generated files and the SDK. Use the SDK generated
by this source CLI, then overlay the desired project. The scripts record the
bench's serial and probe paths; adjust them on another bench.

## Managed release

[Release 2026.12.09](https://github.com/weirdparts/weirdo/releases/tag/ag32-fabric-2026.12.09)
contains all changes above. The four macOS/Linux ARM64/x86-64 packages each
rebuilt the continuous-read RAM design from Verilog and emitted the same
`87ba3d9362c49cbaf2450f9e350bf7734ba216c177f8622474ad107ca2a54f90`
image with seed 4. `host-checks.json` and the smoke logs preserve the results.
All four archives reproduced byte-identically on a second packaging run.
`archives.json` and `reproducible.json` record the digests.

The CLI downloaded the published package into a new release directory, built
six fresh projects and loaded each through managed OpenOCD. Engine, external
Yosys and OpenOCD overrides were unset. `managed-board.log` records both PLL
checks, 87,040 comparisons per 512-byte variant, 184,320 two-array comparisons
and 10,003,373 continuous one-cycle reads, all with zero errors.
`managed-wbig12.log` also records a fresh Verilog build and ten successful
rounds of the twelve parallel lanes, their original combinational sum and CRC.
Each round updates all twelve lanes 1,000 times. The high-rate clock probes explicitly retain `allow_timing_failure`, as above.

Each `*-managed-project.tar.gz` pins the published release and contains the
stronger probe firmware. Create a Diretta Rust project with this CLI to obtain
the SDK, then overlay a bundle and run `weirdo sync` and `weirdo run --no-monitor`.
`managed-board.py` shows the bench commands and response assertions.
The earlier `*-project.tar.gz` bundles preserve the source-qualified checkpoint.

The local host suite passed 104 unit tests, four unchanged golden images,
1,234 parity tests, release clippy, CLI tests and clippy, the dependency audit
and the 48-page documentation build. Five engine hardware tests and twenty
CLI integration tests remain ignored in their host suites. GitHub Actions
remains blocked by billing. Generated Diretta projects select `2026.12.09`;
earlier release manifests and assets are unchanged.

## Runtime impact

| Board/part and boot mode | Rust | Embassy | Arduino | MicroPython | Weirdo/templates | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| Diretta v0, AG32VF303KCU6, SRAM | hardware-passed: 177/199 MHz PLL both 512-byte probes and the bounded two-array 1024-byte RAM | unsupported: no AG32 executor | unsupported: no AG32 core | unsupported: no AG32 VM port | hardware-passed: managed download, six clean projects; template pin 2026.12.09 | not affected: SRAM loads only |
| Q32 persistent boot | not affected: no startup or HAL changes | unsupported | unsupported | unsupported | build changes shared; persistent regression pending | existing recovery implementation unchanged |
| L48/L64/L100 | pending: no boards available; no new package support claimed | unsupported | unsupported | unsupported | existing availability retained | not affected |
