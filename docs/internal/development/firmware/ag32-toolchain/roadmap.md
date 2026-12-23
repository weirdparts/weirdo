# AG32 fabric toolchain: what is left

`ag32-fabric` matches AGaMEMnon: every stage was compared with it output for output, 1,230 of its tests carry over, and the reference designs pass on the board (see [rust-toolchain.md](rust-toolchain.md)). Against AGM Supra it builds the designs measured faster (8 lanes: 28 s against 35 s), packs them slightly denser (8 lanes: 1,385 slices against 1,407), and routes a 10-lane core Supra cannot. What follows is what Supra or the silicon offers that `ag32-fabric` does not yet, and the work toward better placement and shorter builds. Items marked *unverified* still need checking against Supra's documentation and tools.

## Packages

- The engine accepts all four package names. L64 and L100 support internal fabric without user pins, including processor readback and shared or split PLL clocks. [Source builds and Supra comparisons](../../validation/ag32-pad-free-packages-2026-12-13/README.md)
- L48 images match AGaMEMnon on 58 earlier fixtures. The compiler also builds all 15 combinations of left-edge output pins 25 through 28, with byte-exact reference images. Physical testing on an L48 board remains open. [L48 routes and vendor pad controls](../../validation/ag32-l48-left-outputs-2026-12-14/README.md)
- On Q32, only the diretta's header pins are proven on the board; there is no electrical or package-wide timing qualification.
- [Twelve routed vendor builds](../../validation/ag32-package-pads-2026-12-13/README.md) now check all 187 entries in the four package bond maps as both inputs and outputs. Changing only the constraints moved all 187 to the predicted alternate pads. The source compiler drives all 16 L64 and 24 L100 top-edge outputs together on each target. Three shared die pads were tested on the Diretta. [Full banks, reversed assignments and bench captures](../../validation/ag32-top-bank-2026-12-14/README.md)
- [Mixed output banks](../../validation/ag32-mixed-outputs-2026-12-14/README.md) add L64 pins 33–36 and L100 pins 51–54 on the left edge. Both targets route those four alongside the entire top edge, for 20 and 28 concurrent outputs.
- [All mapped outputs](../../validation/ag32-output-ring-2026-12-14/README.md) now route together in both pin orders on L64 (49 outputs) and L100 (78 outputs). Four feeder paths combine independently observed connections.
- [Fixed inputs and mixed directions](../../validation/ag32-input-ring-2026-12-14/README.md) cover the same 49 L64 and 78 L100 pins. The compiler routes each input alone, every input together, and alternating inputs and outputs. Full-package tests also check one and two stages of sampling with the processor clock. The entry routes are inferred from vendor images.
- [Dynamic outputs and bidirectional pins](../../validation/ag32-package-enables-2026-12-14/README.md) work in source builds on all 49 L64 and 78 L100 assignments. Each package routes a full bank with separate data and enable bits per pin and simultaneous readback. Thirteen vendor input patterns also identify the receiver bit of every pin individually. Pin clocks, electrical behavior and on-board qualification remain open on both packages.

## Clocks

Done: exact PLL ratios up to 248 MHz, including the high oscillator regime
released in 2026.12.09. The post-divider is byte 152 bit 2, isolated by
a vendor differential build. 177 and 199 MHz passed the board and measured
about 21 ppm above nominal. See the [qualification record](../../validation/ag32-parity-2026-12-09/README.md).
Also done: a core's clock faster than the processor's (`core_mhz` above `clock_mhz`
when one PLL oscillator makes both). A `pwm` core runs exact at 248 MHz, with
margin to 272 MHz: its counters split into a 4-bit part that steps every clock
and a 20-bit part with two clocks to settle, the driver computes the reload
values, and the build gives the core's write-only registers two clocks.

The source engine and CLI accept PIN21 through
[physical buffers 0 through 4](../../validation/ag32-pin-buffers-2026-12-18/README.md)
at up to 6 MHz for
autonomous logic on [all 132 Q32 logic tiles](../../validation/ag32-pin-distribution-2026-12-15/README.md).
Both plain and registered IO5-enabled shift registers passed on the Diretta.
Unconstrained designs with at most 16 flip-flops keep the original X19Y12
placement. The published 2026.12.10-r2 engine supports the earlier 500 kHz,
single-tile profile. The source engine also clocks both ports of up to
[four 512 × 18 memories](../../validation/ag32-pin-ram-banks-2026-12-17/README.md)
from PIN21. The project must be autonomous. The
[split-clock profile](../../validation/ag32-split18-2026-12-15/README.md)
can clock either RAM port and its associated registers from the 10 MHz
system PLL while the other port runs from PIN21. IO5 gates only PIN21.

The [normal source CLI record](../../validation/ag32-pin-clock-cli-2026-12-09/README.md)
passes 8840 expected transitions and stopped-clock processor startup. An optional
IO5 enable now adds falling-edge-registered gating through the same normal CLI
flow. The [gate record](../../validation/ag32-pin-gate-2026-12-10/README.md)
retains two generated images, 8840 matching transitions for each, disabled-clock
checks, high-clock enable checks and independent processor startup. The
[2026.12.10 managed release](../../validation/ag32-release-2026-12-10/README.md)
packages both profiles for all four hosts. Fresh CLI projects pass the same
8840-transition checks and stopped-clock startup using downloaded packages.

The [four-site BRAM test](../../validation/ag32-split-ram-clock-2026-12-11/README.md)
separately clocks the write and read ports from PIN21 and PIN5 in vendor images.
Every site returned 512 correct words after the write clock stopped.
The [two-input source profile](../../validation/ag32-dual-pin-2026-12-16/README.md)
uses PIN21 and PIN5 together for independent registers or RAM.
Both port assignments passed through the CLI at X13Y4. PIN5 defaults to buffer 1
when PIN21 uses buffer 0. It cannot also gate PIN21. The [IO5 burst tests](../../validation/ag32-io5-rate-2026-12-18/README.md)
cover rates through 7.5 MHz and concurrent IO5 and 6 MHz PIN21 accesses
to disjoint addresses in all four RAMs. The source CLI accepts an optional
`second_max_hz` and checks the selected engine's limit.
The [four-site extension](../../validation/ag32-external-ram-sites-2026-12-17/README.md)
adds X13Y1, X13Y2 and X13Y3. Each site passed both external clock orders,
both orders with the system clock, shared PIN21 and gated read-first tests.
The [simultaneous array tests](../../validation/ag32-pin-ram-banks-2026-12-17/README.md)
cover all six pairs, all four triples and all four sites together at 6 MHz.
The common clock can use a registered or combinational IO5 enable. The
[split-clock array tests](../../validation/ag32-split-ram-banks-2026-12-17/README.md)
also cover four simultaneous memories in both clock orders with PIN5 or
the 10 MHz system clock. The
[mixed-order tests](../../validation/ag32-mixed-ram-clocks-2026-12-17/README.md)
send data through RAM in both directions in one design. Each bank can
assign the same two clocks to its ports in either order.

[PIN21 gate mode selection](../../validation/ag32-combinational-gate-2026-12-18/README.md)
now covers both registered and combinational gating from IO5 on buffer 0.
The source CLI retains registered behavior by default. Matching-seed images
differ only in the mode bit and CRC. Four common-clock RAMs and four split
RAMs passed the combinational gate test.

[IO5 gating on all five buffers](../../validation/ag32-gated-buffers-2026-12-18/README.md)
extends both modes to PIN21 buffers 1 through 4. Each route passed the
divider, 132-tile and four-RAM tests on Diretta. The [independent clock tests](../../validation/ag32-dual-buffers-2026-12-19/README.md)
cover all 20 ordered pairs of distinct PIN21 and IO5 buffers. Four split
RAMs also passed with each buffer in both roles.

The [three-clock tests](../../validation/ag32-three-clocks-2026-12-19/README.md)
combine both external inputs with the 10 MHz system clock. Diretta ran
overlapping counters and four-bank transfers from the system clock through
either external domain to the other. All six direct register crossings failed
validation. Continuous PIN5 timing, additional input pins, arbitrary clock
domains and general clock-domain crossings remain open.

The [clock witnesses](../../validation/ag32-clock-oracles-2026-12-09/README.md)
and [buffer record](../../validation/ag32-clock-buffers-2026-12-09/README.md)
retain vendor routes and the separately tested selector/mode fields.
No L48/L64/L100 board or fast scope is available for package or electrical
qualification.

## Timing constraints and model

Done: `[fabric.timing]` takes multicycle and false paths (by core) and input and
output delays (by pin, pad delay added); every image's `build.log` has its
critical paths; `allow_timing_failure` builds past a timing miss as Supra does.

The model uses the vendor library's worst-case corner, as Supra does, and matched
Supra on the 24-bit counter it was compared on. The board runs well above it at
room temperature (a counter timed at 158 MHz ran exact at 248 MHz). That margin is
kept on purpose.

Source-specific `from`/`to` exceptions and physical-delay Fmax are implemented.
R1 had a split-clock selection error: a slower physical domain could hide a
faster domain's failed target. R2 selects the worst frequency/target margin and
requires one matching physical clock rate for source-specific multicycle rules,
even beneath destination-wide exceptions. See the [R2 record](../../validation/ag32-mixed-clock-2026-12-09/README.md)
for the regression, four rebuilt packages and managed hardware checks. The
[original timing record](../../validation/ag32-timing-2026-12-09/README.md) retains
its original scope; R1 is a prerelease with the known issue documented.
Unrelated-clock phase constraints remain explicitly refused.

## Pads

Done: open drain, bus hold, slow slew and low drive, beside the pull-up: the
settings Supra offers (it has no pull-down). Their bits were found by building
all 17 fabric pins with each setting in Supra; open drain and bus hold were
checked on the board. Left: measuring slew rate and drive strength, which needs a
faster instrument than the bench's logic analyzer.

## Processor bus

The bus to fabric cores stays capped at 200 MHz. Built at 248 MHz, the best lane
paths reached 198 MHz in the lane model (calibrated on the board), and the image
hung on the board. Going further needs a different bridge structure at the lanes.

## Block RAM

The separate-address 512 x 8 failure is fixed. Pruning only marked, unused
processor bus buffers frees its required ingress. Shared and independent-address
probes each passed 87,040 address/data walking comparisons. A bounded 1024 x 8
two-array profile also builds through the normal release-strict CLI. It passed
184,320 full-depth comparisons and 10,003,351 one-read-per-clock comparisons
with one-cycle latency. The qualified shape uses Q32 Y4/Y3, x18 Port-A byte
memories at 10 MHz. Other modes, clocks and additional arrays remain unqualified. A [512 x 16 word composition](../../validation/ag32-ram16-2026-12-10/README.md)
using two explicit byte arrays now passes 128,000 full-word comparisons and
30,001,068 continuous one-cycle reads. An [ordinary single-block 16-bit declaration](../../validation/ag32-word16-2026-12-10/README.md)
now passes 128000 CPU comparisons and 30000000 one-cycle reads at each of
10 and 20 MHz. The padded x18 mapping uses one array; a negative scoreboard
control detects all ten million injected errors. Other rates and physical
widths remain outside these qualifications.
A [native 512 x 18 record](../../validation/ag32-native18-2026-12-10/README.md)
now qualifies the full word in one block: 138240 independent address/data
comparisons and 30001077 one-read-per-clock comparisons pass at 10 MHz. Its
CPU probe uses an output register after the memory read. The direct word-to-bus
form failed automatic placement. A [follow-up](../../validation/ag32-ram-modes-2026-12-10/README.md)
qualifies direct readout without the extra register using an explicit X13Y4
memory placement, passing 138240 comparisons. It also qualifies the exact
single-port read-first collision shape with 276480 old/new-word comparisons.
The unregistered dynamic-mask probe fails that follow-up. A
[registered-ingress follow-up](../../validation/ag32-masked-ram-2026-12-10/README.md)
now passes 1105920 comparisons across native and inferred masked x18 memories.
The source admits that bounded Q32/X13Y4/10 MHz profile and refuses other
dynamic-mask paths outside research mode. The immutable 2026.12.10 package
lacks this update. The [R1 managed release](../../validation/ag32-masked-release-2026-12-10/README.md)
packages it for all four hosts. Fresh projects pass another 552960 CPU
comparisons and 30000000 continuous masked-write checks, with a negative
scoreboard control. R2 supersedes R1 as the default and generated-project pin.
A [source-engine placement fix](../../validation/ag32-auto-ram-2026-12-10/README.md)
now builds the unconstrained direct-read case and passes 138240 further
comparisons using the exact qualified image. R1 assets remain unchanged.
The [R2 release](../../validation/ag32-read-policy-release-2026-12-10/README.md)
packages the placement fix and the later spatial/timing retry improvements.

The [read-policy correction](../../validation/ag32-read-policies-2026-12-10/README.md)
fixes a separate mapping bug: R1 advertised write-first and no-change to Yosys
but emitted native read-first behavior for both. R2 implements the requested
logical policy at the same read edge with forwarding/hold logic, leaving native
write-through bits unqualified. Each corrected policy passes 552960 CPU
comparisons and 30000000 cycle comparisons, including consecutive writes.
The negative cycle oracle detects all ten million injected errors. Qualification
is one Q32/X13Y4 x18 Port-A array at 10 MHz. That release tested Port B in the model.
An [explicit zero initializer](../../validation/ag32-zero-init-2026-12-11/README.md)
passes first-read checks at all 512 addresses on three powered SRAM loads of the
write-first profile. Two reloads followed verified nonzero writes to every word.
The [nonzero initializer experiment](../../validation/ag32-q32-ram-init-2026-12-11/README.md)
identifies all 9,216 X13Y4 initializer bits and verifies the full Verilog
pattern after three powered SRAM loads. The source engine accepts this
single-port, full-word Q32 profile at 10 and 20 MHz. All three read policies
passed startup and full-array write/readback at each rate. At 20 MHz each
passed 13,824 write-edge snapshots, and the wrong-policy control detected
all 13,824 mismatches. The packaged R2 engine
still refuses it. Cold power-on and further initializer clock rates remain open.
The [initialized masked-RAM tests](../../validation/ag32-masked-init-2026-12-11/README.md)
cover registered Port-A writes to both nine-bit lanes at 10 and 20 MHz.
Each address received each possible mask as its first write after SRAM
configuration. Both inferred and native x18 RAM preserved the initialized
bits in disabled lanes. The source packer and bitstream generator check the
registered inputs. Masked operation at higher rates remains open.

The [Port-B hardware tests](../../validation/ag32-portb-2026-12-11/README.md)
cover a separate full-word Port-B write and synchronous Port-A read on
the same MCU clock. Native and inferred 512 × 18 arrays at X13Y4 returned
the old word on all 13,824 same-address collisions per design at each of
10 and 20 MHz. Later reads returned the stored new word. A native dual-write design also stored both independent words on every one
of 13,824 simultaneous writes to distinct addresses per rate. Suppressing
Port A in the control lost every A update while every B write passed.
The [two-write inference test](../../validation/ag32-two-writes-2026-12-11/README.md)
also implements Verilog write priority when the two addresses coincide.
The lower-priority physical write is suppressed on that edge, and the
synchronous read returns the old word. The [Port-B mask tests](../../validation/ag32-portb-mask-2026-12-11/README.md)
cover two independently enabled nine-bit lanes and full-word synchronous
Port-A reads at 10 and 20 MHz. Each native and inferred collision probe
returned the old word for all 55,296 masked writes per rate. Disabled lanes
retained the previous contents. The [core-clock regression](../../validation/ag32-core-ram-clock-2026-12-11/README.md)
checks both active RAM clock inputs with 20/10 and 10/20 MHz processor/core
clocks. Each corrected placement returned the old word on all 13,824 write
edges and the new value on later reads. The [first-write Port-B tests](../../validation/ag32-portb-init-2026-12-13/README.md)
cover a fully specified 512 × 18 initializer and all four lane masks at
10 and 20 MHz on the MCU bus clock.

The [external-clock RAM tests](../../validation/ag32-pin-ram-2026-12-15/README.md)
and the [lower-site tests](../../validation/ag32-external-ram-sites-2026-12-17/README.md)
cover Q32 X13Y1 through X13Y4, a full-word B writer and an A reader sharing the PIN21 clock
at up to 6 MHz. Both the continuous and registered IO5-enabled paths return
the old value on a same-address write edge. With PIN21 and either the system
clock or PIN5, both directions passed after the writer stopped. Same-address
collisions across independent clocks, cold power-on contents and simultaneous
physical writes to the same cell remain unqualified.
See the [December 9 record](../../validation/ag32-parity-2026-12-09/README.md).

## Placement

Done: incremental scoring of tile-compaction moves, up to fifteen extra HeAP
placements per seed, spreading on alternating variants, and timing checks that
reject placements before routing when they already miss the target. Placement
timing misses and router stalls have separate failure summaries.

When HeAP cannot legalise a region-constrained placement, automatic retries
reduce the processor-fed cone depth from eight to four, two and one. An explicit
depth is preserved. This makes `wbig10` fit at 98% of slices: it was constrained
by its processor region, not total device size. Fabric paths report 40.7 MHz
and processor lanes 22.5 MHz, both above the 10 MHz target; ten rounds passed
on the board with no errors.
`wbig12` now builds through the [normal CLI](../../validation/ag32-cli-2026-12-08/README.md).
Near-capacity dense Q32 designs use connectivity partitioning, twelve-register
enable groups and priority for groups with few legal placements. The resulting
image preserves parallel updates and combinational sum timing and matches the
board-qualified experiment. The revised package is 2026.12.08-r1.

A [bounded routing-feedback update](../../validation/ag32-feedback-2026-12-10/README.md)
now weights nets involved in an initial localized routing failure. Seeds 3 and 4
of the retained ten-lane core improve from 1234/1052 seconds to 260/270 seconds.
A broad initial failure preserves the baseline retry sequence: seed 7 keeps
its known passing image. Original-cycle `wbig12` also reproduces its released
image. Each final image passes ten hardware rounds. These are single paired
measurements on the retained corpus, not a general speed guarantee.

A [spatial spreading follow-up](../../validation/ag32-spatial-spreading-2026-12-10/README.md)
records overused routing resources by tile. Four late HeAP variants reserve
advisory placement space around hot tiles, while keeping the original twelve
variants in their existing order. Reservations use at most half the globally
spare slots and one quarter of a tile's available slots. They do not remove
physical BELs. The retained seed-7 placement that stalled with 371 conflicting
wires now routes in 484 iterations and passes ten hardware rounds. Ordinary
`wbig12` reproduces its exact qualified image. This is one controlled replay,
not a general speed guarantee. R2 now packages this improvement.

Timing-driven HeAP weights and simulated-annealing refinement after HeAP are
already active in the normal flow. The [placement audit](../../validation/ag32-placement-audit-2026-12-10/README.md)
corrects their former listing as unfinished and fixes a disabled-timing bug:
`--no-tmdriv` now excludes HeAP criticality weights as well as refinement timing
costs. Default timing-driven placement retains its existing behavior.

A [timing-aware compaction follow-up](../../validation/ag32-timing-compaction-2026-12-10/README.md)
now refreshes the placer's existing criticalities before compaction. Its
incremental cost rejects moves that worsen fixed criticality-weighted predicted
delay, and uses that cost before wire length when packing scores tie. The first
twelve variants keep their existing behavior; the four late spatial variants
also enable this timing guard unless explicitly disabled. A controlled Q32
replay routes and passes ten hardware rounds. Model frequency changes are mixed;
this is an additional retry heuristic, not a general timing or speed guarantee.
R2 now packages this improvement.

During timing-aware compaction the source engine now reruns static timing
after each accepted cluster move. A change in arc criticality updates the
score used by the next move. The [paired placement replays](../../validation/ag32-compaction-refresh-2026-12-13/README.md)
exercise ten- and twelve-lane designs and preserve the original wbig12 image.
On a single-wire stall the source router can retry that same placement with
critical neighbours movable. This recovered the forced seed-4 feedback
placement at 10 MHz and passed ten 1,000-update Q32 rounds. Broader congestion
on a different placement still stalled.

Left: broader qualification and tuning of spatial spreading and timing-aware
compaction on difficult routes. More placement
attempts improve the chance of finding a route; they do not remove difficult
placements.

## Build speed

Done: failed seeds immediately hand their slot to the next seed, rather than
waiting for a whole wave, and the first image that meets timing cancels the
remaining attempts. If timing failure is allowed, the engine tries every seed
and keeps the closest result. Each seed's log reports time by build phase.

The earlier independent `wbig10n` check passed seeds 1, 2, 5, 6 and 8. The
[follow-up](../../validation/ag32-repairs-2026-12-08/README.md) recovers seeds 3,
4 and 7 using additional deterministic HeAP variants after router stalls. All
three also pass ten rounds on the board. Dense builds can still take many
minutes; these retries improve completion without removing congestion. Spatial
spreading now uses actual failed-route feedback; predicting bad placements before
the first route is still open. Parallelising placement itself, beyond the seed
pool, is also open.

The [placement validation record](../../validation/ag32-placement-2026-12-08/README.md)
contains the frozen corpus, hardware results and paired build measurements.

## Tools around the flow

Done: a `scope` library core, a logic analyzer like Supra's, recording eight
probes (board pins or other cores' pins) into 512 samples around a trigger.

Left: CI is not running (billing). The Linux steps of both release workflows ran
in an Ubuntu 24.04 container; the macOS steps install Homebrew packages not on
the development machine and were not run as written.

## Suggested order

1. Placement quality (in progress).
2. Clocks from pins, gated clocks and further clock domains.
3. Packages: the largest job, and it needs boards.

## Bounded clock profiles

Five constrained vendor pin-clock buffers pass 8000 matched transitions total.
A separate mode-bit witness distinguishes registered and combinational gate 0.
The source has typed selector banks with exclusive tile-input assignments.
Each of the five PIN21 routes owns the pad and 81 selector bits, with
a declared limit of 6 MHz on the source engine. The IO5 gate adds a
separately owned pad and five-hop corridor with 31 selector bits. Both source
and normal CLI hardware paths pass, including processor initialization while
the external clock is stopped. The four-host 2026.12.10 release covers the
original 500 kHz limit. The all-tile extension has passed local Apple Silicon
package tests. Publishing it across hosts and the broader clock, placement,
package and electrical work above remain open.
