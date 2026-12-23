# Timing-aware tile compaction

The source engine can now account for timing during its architecture-specific
tile compaction after HeAP and simulated-annealing refinement. The retained
ten-lane seed-7 design routes with the new mode and passes ten hardware rounds
on Diretta Q32. The original-cycle twelve-lane workload retains its exact
qualified image. Managed release assets are unchanged.

Previously the compactor ranked whole-cluster moves by occupied tiles,
concentration and wire length. A shorter total net can still lengthen its
critical connection. The new regression demonstrates that case with a
zero-criticality sink and a critical sink. Wire length decreases while the
critical arc's predicted delay grows from 0.1 to 0.3 ns.

The placement hook now requests a fresh snapshot from the existing timing
oracle only when timing-aware compaction and timing-driven placement are both
enabled. It retains the oracle's configured timing analysis, including its
exceptions. Ignored drivers and clock sinks do not contribute; zero-criticality
arcs have zero weight. The advisory cost is the sum of predicted routing delay
times squared criticality, rounded per arc to weighted picoseconds. These cost
units are not a measured physical path delay.

Packing remains the first objective. When occupied-tile and concentration
scores tie, timing cost precedes wire length. Every accepted cluster move must
also keep weighted timing cost at or below the cost before that move. Only
affected nets are rescored during candidate trials. A full final rescore must
exactly match the incremental result and must not exceed the initial timing
cost. All existing placement, region, fixed-BEL and routed-endpoint predicates
remain in force. Final path timing and strict routing admission still apply.

Criticalities stay fixed during compaction. A different critical path can emerge
after moves, and a lower weighted routing cost does not guarantee better Fmax.
The paired result demonstrates that limit. Both cases use the same frozen
netlist, graph, seed, beta, spatial feedback and 10 MHz target. The control uses
the preceding engine with timing mode zero; the candidate sets
`AGRV2K_TILE_COMPACT_TIMING=1`.

| Measurement | Control | Timing-aware candidate |
| --- | --- | --- |
| Occupied tiles | 129 to 127 | 129 to 128 |
| Accepted cluster moves | 10 | 8 |
| Fixed weighted cost | Not recorded | 92814 to 92790 |
| Timing-worsening candidates rejected | Not recorded | 574 |
| Router iterations | 484 | 487 |
| Architecture-failed arcs | 0 | 0 |
| Final model fabric frequency | 38.05 MHz | 37.48 MHz |
| Final model processor-lane frequency | 17.92 MHz | 18.39 MHz |

Both model targets pass at 10 MHz. Compilation and other replay work ran
concurrently, so retained wall times are diagnostic rather than a paired
speed benchmark. No new frequency, phase, electrical or environmental
qualification is claimed.

The candidate image is
`1855578d928b8489f36d696d12077b824474fbeaaa4b93d21c41e39a4c7fd6a8`.
Strict bit generation maps every data PIP with zero unmapped PIPs. Ten SRAM
hardware rounds pass 10000 parallel updates, checking each lane, immediate sum,
step count and CRC against the processor reference with zero errors.

The ordinary twelve-lane replay still produces
`52363c2eca47f36c84e64c40223fb3c0fdadbafa5d7e22f41e3a01862ce4a3ff`.
Its source and cycle contract are unchanged. The board is restored through the
managed R1 CLI to that workload, and ten more rounds pass with zero errors.
No persistent writes occur.

The first twelve normal placement variants retain their original behavior.
The existing four late spatial variants now request timing-aware compaction
unless `AGRV2K_TILE_COMPACT_TIMING=0` is explicit. An explicit value of one
enables it earlier, as in this controlled replay. Disabling compaction or
using `--no-tmdriv` disables the timing refinement. A regression uses an oracle
that panics on any criticality query to verify the latter on the real
architecture. Malformed option values are refused. The experiment does not
demonstrate twelve failed variants followed by a successful thirteenth attempt,
and does not measure a full normal CLI build with the new image.

The complete unit run passes 132 tests with five existing hardware/research
tests ignored. All 1239 parity cases, the replay-binary test and all seven
unchanged golden builds pass. All-target release Clippy with warnings denied,
formatting, Markdown links and the 48-page documentation build pass.
Verification logs, exact inputs and images, the source patch,
hardware observations and artifact digests are retained here. Run
`python3 check-results.py` here for the offline checks. Completed, regenerable
device-test caches were removed before the separate golden and parity runs;
the cleanup record preserves paths and sizes.

This closes the missing timing objective in tile compaction for the source
engine. Broader workload qualification, criticality refresh during refinement
and the other [roadmap gaps](../../firmware/ag32-toolchain/roadmap.md) remain open.

| Board/part and boot mode | Rust | Embassy | Arduino | MicroPython | Weirdo/templates | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| Diretta Q32 SRAM, retained ten-lane core at 10 MHz | Timing-aware image passes ten rounds | Unsupported AG32 adapter | Unsupported | Unsupported | Source-engine late retry integration; frozen replay qualification | SRAM only, unchanged |
| Diretta Q32 SRAM, original-cycle twelve-lane core | Exact image retained; managed R1 restored | Unsupported AG32 adapter | Unsupported | Unsupported | Existing managed flow retained | Unchanged |
| Other packages, boot modes and workloads | No new qualification | Unsupported AG32 adapter | Unsupported | Unsupported | Existing admission retained | No new qualification |

No HAL, ABI, startup, runtime adapter or persistent recovery changes.
