# Timing-driven placement audit

The roadmap listed timing-driven HeAP weights and local refinement after HeAP
as unfinished. Both already run in the ordinary source engine. This audit
corrects that status and fixes the disabled-timing path. It adds no new
placement heuristic or performance claim.

`pnr::run` supplies `AnalyserTiming` to the placer. HeAP weights each sink using
its criticality, timing weight and criticality exponent, and refreshes timing
between iterations. After legalization it calls `placer1_refine`, whose
simulated-annealing cost includes timing when enabled. The architecture then
performs its own tile compaction. That later objective still uses tile count,
concentration and wire length; it does not optimize timing directly.

The retained [dense feedback replay log](../ag32-feedback-2026-12-10/replay-check/pnr.log)
shows both stages on the accepted ten-lane case. HeAP finishes in 4.49 seconds.
Refinement reduces its logged timing cost from 27 to 14 and wire length from
8508 to 7003. These are existing internal costs from one retained run, not
frequency measurements or evidence of a new speedup.

The audit found an actual flag bug. With `--no-tmdriv`, HeAP skipped later
timing refreshes but still loaded initial criticalities and used them in its
equations. The new regression queried 517 criticalities with timing disabled
before the fix. HeAP now skips that snapshot and gates the timing multiplier
on `timing_driven`. Timing analysis used for reporting is a separate concern.

The regression places the same anchored netlist with arbitrary nonzero
criticalities and with `NoTiming`. With timing disabled the placements must
match, stay legal and make no criticality queries. Its enabled control must
query criticality and place legally. The complete unit run passes 130 tests,
with five existing hardware/research tests ignored. `regression-before.log`
retains the expected failing run, and `unit-after.log` retains the pass.

All 1236 parity tests pass, including the existing timing-on/off fixed carry
footprint checks. All seven end-to-end golden builds reproduce their accepted
image hashes. All-target release Clippy with warnings denied, formatting,
Markdown links and the 48-page documentation build pass. Logs, the source
patch, command list and digests are retained here. Completed, regenerable host
and device caches were removed to make room for these checks; their paths and
sizes are recorded in `cache-cleanup.json`. Firmware and hardware evidence
were preserved. Run `python3 check-results.py` here for the offline checks.

The source fix does not update immutable managed release assets. It applies to
source-engine builds using the disabled-timing option. The default path is
checked against the existing golden images. General congestion-aware spreading,
the later compaction objective and the other [roadmap gaps](../../firmware/ag32-toolchain/roadmap.md)
remain open.

| Board/part and boot mode | Rust | Embassy | Arduino | MicroPython | Weirdo/templates | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| Diretta Q32, existing SRAM and flash profiles | Existing qualification retained | Unsupported AG32 adapter | Unsupported | Unsupported | Source engine flag fix; managed package unchanged | Existing recovery unchanged |
| Other packages, modes and clock profiles | No new qualification | Unsupported AG32 adapter | Unsupported | Unsupported | Existing admission retained | No new qualification |

No HAL, C ABI, startup, runtime adapter, firmware or persistent programming
changes. No new hardware qualification is inferred from placement costs.
