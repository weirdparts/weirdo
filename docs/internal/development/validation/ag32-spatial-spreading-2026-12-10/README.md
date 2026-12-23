# Spatial congestion spreading on Q32

The source engine now records where failed routes overuse physical wires and
uses that map for additional HeAP spreading attempts. The retained ten-lane
seed-7 placement, which stalled with 371 conflicting wires, now routes in 484
iterations with zero conflicts and zero architecture-failed arcs. Its image
passes ten hardware rounds on the Diretta Q32. All lanes, the immediate sum,
step count and CRC agree with the processor reference across 10000 parallel
updates. The clock target remains 10 MHz.

The prior feedback only increased attraction between selected conflicting
nets. Broad initial failures deliberately kept those weights unchanged. The
new `tile_overuse` rows retain the sum of excess owners per physical wire at
each tile. Virtual LUT-permutation wires are excluded. The existing graph and
design digest binds the map to its source. Legacy schema-2 reports without
tile rows continue to replay with the original behavior.

When spatial spreading is enabled, the spreader reserves advisory slots at
hot tiles. It reserves at most a quarter of a tile's available BELs and at
most half the bucket's globally spare capacity. Buckets with fewer than four
available BELs at a tile are left alone. Fully occupied buckets receive no
reservation. The physical device graph and every placement predicate remain
in force; reservations guide the analytic spreader only. Global spare capacity
does not prove that a region-constrained cluster can fit. Failed placements
still fail and advance through the bounded retry sequence.

The normal source engine keeps the original twelve variants first. If twelve
variants fail and the last stalls in routing, four additional attempts reuse
the first four random streams with spatial feedback. `AGRV2K_ROUTING_FEEDBACK=0` or
`AGRV2K_ROUTING_SPREAD=0` keeps the original twelve-attempt limit. Explicit
`AGRV2K_ROUTING_SPREAD=1` enables the new behavior earlier for a controlled
comparison. This test uses that explicit setting with a frozen synthesized
netlist. It does not measure a full CLI build or demonstrate twelve failed
variants followed by a successful thirteenth attempt.

The control and spatial replay have the same netlist, device data, seed, beta,
timing targets and broad feedback. Only the spreading flag differs. The control
reproduces the original failure. The tile map was first reconstructed from all
371 rows of the retained wire-conflict log, with its total checked against the
captured feedback. A fresh run through the new live router writer reproduces
the complete report, including every tile row. Broad feedback still does not
enable targeted net attraction. The successful image is
`a2859387f6946a5874bf2b848aaa09252e66f604c57ab013065d6f52c9aebaef`.
Strict bit generation maps every data PIP with no unmapped PIPs. Both fabric
and processor-lane timing pass the 10 MHz target. Timing-model values and
router iteration counts are not electrical or clock-rate qualification.

A separate ordinary replay of the original-cycle twelve-lane design reproduces
`52363c2eca47f36c84e64c40223fb3c0fdadbafa5d7e22f41e3a01862ce4a3ff`.
Its RTL, parallel lane updates and combinational sum are unchanged. The board
is restored through the managed R1 CLI to that workload; ten more hardware
rounds pass with zero errors. Programming uses SRAM only.

The new regression checks spatial feedback admission, foreign tiles, legacy
reports, the spare-capacity budget, rare resources and fully occupied buckets.
The complete unit run passes 131 tests with five existing hardware/research
tests ignored. The replay-binary test and all seven golden builds pass. The
parity run passes 1232 cases and encounters four temporary-database failures
from a full disk. Removing completed, regenerable test caches allows all four
to pass on a targeted rerun, covering all 1236 cases. Both logs and the cleanup
paths and sizes are retained. All-target release Clippy with warnings denied,
formatting, Markdown links and the 48-page documentation build pass. Commands
and artifact digests are retained with the experiment. Run
`python3 check-results.py` here for the offline checks.

This qualifies one counterfactual placement on one Q32 board. It establishes no
general build-time improvement, optimal placement, additional clock domains,
RAM modes, processor-bus rate or package support. Broader congestion tuning,
prediction before routing and timing-aware tile compaction remain open. The
immutable managed release assets are unchanged; this improvement currently
requires the source engine. See the [roadmap](../../firmware/ag32-toolchain/roadmap.md).

| Board/part and boot mode | Rust | Embassy | Arduino | MicroPython | Weirdo/templates | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| Diretta Q32 SRAM, retained ten-lane core at 10 MHz | Spatial image passes ten hardware rounds | Unsupported AG32 adapter | Unsupported | Unsupported | Source-engine retry integration; frozen replay qualification | SRAM only, unchanged |
| Diretta Q32 SRAM, original-cycle twelve-lane core | Exact qualified image; managed R1 restored and passes ten rounds | Unsupported AG32 adapter | Unsupported | Unsupported | Existing managed flow preserved | Unchanged |
| Other packages, boot modes and workloads | No new qualification | Unsupported AG32 adapter | Unsupported | Unsupported | Existing admission retained | No new qualification |

No HAL, ABI, startup, runtime adapter or persistent recovery changes.
