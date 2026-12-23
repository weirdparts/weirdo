# Routing feedback for dense placement

The placer now reuses localized conflicts from an initial failed route to
weight the affected nets on later deterministic HeAP attempts. Two retained
dense cases build about four times faster. Broad initial congestion preserves
the existing retry sequence, including the known passing seed-7 placement.
Physical capacity, route legality and timing admission are unchanged.

## Completed comparison

| Frozen case | Baseline seconds | Candidate seconds | Placement attempts, baseline / candidate | Image |
| --- | ---: | ---: | --- | --- |
| `wbig10n`, seed 3 | 1234.235 | 260.041 | 12 / 2 | New image, hardware passed |
| `wbig10n`, seed 4 | 1052.118 | 270.009 | 8 / 2 | New image, hardware passed |
| `wbig10n`, seed 7 | 440.298 | 447.256 | 6 / 6 | Exact baseline image |
| Original-cycle `wbig12`, seed 3 | 305.494 | 301.226 | 1 / 1 | Exact released image |

These are single end-to-end measurements on one host, including synthesis.
They establish these cases, not a general speed guarantee or statistical
estimate. Seed 7 is 1.6% slower in this measurement. Its placement attempts and
image are identical to baseline. The qualified `wbig12` has similar build time.
All fabric and processor-lane targets pass at 10 MHz. `results.json` retains
individual frequencies, target rates, input digests, engine digests and images.
`comparison.json` records the attempt counts from the complete build logs.

The baseline is the frozen pre-feedback source engine at `b41c651`, SHA-256
`a32fb171ded4b8096d267203b91ebcdbed29a8fab6d518ccb5dc831b2193d4f5`.
The measured V6 candidate is
`942d3ce3b8d894d0e817cb1f120bd30b245afeb54aeb36e06df0c66b5edc8b0a`.
Its source is base `313f7b7` plus `candidate-v6.patch` and the separately retained
new module `congestion-v6-frozen.rs`. The patch omits that new module because
it was untracked when captured. The frozen data digest is
`2252b530a6c5a11ad07379c61b090d9a49b0774512b94ef55d5638b42618ea5e`.
Synthesis uses the released R2 linked Yosys. Attempts have a 300-second budget.

The engines run one case at a time. Completed baseline measurements for the
three ten-lane seeds were retained from the preceding paired trials; the final
candidate ran seeds 7, 3 and 4 in that order. The qualified twelve-lane candidate
then ran before its baseline. No compiler or other heavy check ran during the
measurements. The initial command used a nonexistent `wbig12` shorthand after
finishing all ten-lane cases; the run resumed the exact existing
`wbig12-qualified-seed3` corpus with the same engines, data and completed records.
That input error is retained and is not a build failure.

The seed-3 baseline predates per-attempt replay capture. Its complete build log,
frozen inputs, frequencies and final image remain available. Other completed
cases retain per-attempt replay metadata, compressed netlists/logs and feedback
snapshots. Decompress a replay's neighboring `.json.gz` before using `--meta`.
The metadata references the local devdb cache, which can be regenerated from
the frozen configuration if the cache is removed.

## Hardware and original timing

Each of the four final images passed ten rounds on Diretta Q32. Each round
performs 1000 parallel lane updates and checks lane states, the sum, the step
count and CRC against software. Every round has zero errors. Exact matching
firmware, fabric images, source, upload logs and raw serial results are retained
under `hardware/`.

The twelve-lane RTL is byte-identical to the qualified R2 source, SHA-256
`4bc1bcfc7c6913f953eafe7d545aa767d647e3a6a2a44c2b2e2e965d1ac16652`.
Its fabric image is also unchanged:
`52363c2eca47f36c84e64c40223fb3c0fdadbafa5d7e22f41e3a01862ce4a3ff`.
All lanes retain their parallel updates and the original combinational sum.
There is no slower sum readout or new busy protocol.

## Feedback contract and replay

A report binds net names and cell connectivity to the physical routing graph.
Virtual LUT permutation resources are excluded from the physical graph digest.
The engine validates positive finite weights, known nets and unique rows.
Mismatched graph/design feedback is ignored. Each seed/run owns its own atomic
report, and later reports keep the best complete routing progress.

Eligibility is decided once from the initial failed route. All arcs must have
reached their sinks, with at most 256 residual resource uses and 256 affected
nets. If that first report is broad or incomplete, subsequent retries retain
baseline exploration even when a later route gets close. Eligible conflicts
receive up to three times the usual quadratic placement attraction. BEL
capacity and the existing legality and timing checks remain mandatory.
`AGRV2K_ROUTING_FEEDBACK=0` disables the automatic collection/reuse mechanism
for internal comparisons.

Replay capture now embeds the feedback actually supplied to an attempt rather
than retaining a path into deleted scratch. `agrv2k-pnr --meta` restores a
read-only temporary copy and removes it after the run. A successful seed-3
attempt was replayed after CLI scratch cleanup, then passed through bitgen.
It reproduces the accepted hardware image exactly, and the original metadata
bytes remain unchanged. `replay-check/` retains that check and its digests.
Unit tests also cover cleanup and preservation after the original file changes
or disappears.

Exploratory results are separate from final acceptance. Unbounded feedback
slowed seed 7 from 440 to 671 seconds. A per-report limit still activated too
late in that case; that incomplete trial was stopped. A tighter resource limit
excluded useful seed-4 feedback and was also rejected. Those partial trials
are not routing failures or completed time comparisons. The final initial-route
guard keeps the known baseline sequence.

## Validation and limits

The combined source passes 126 unit tests, one replay binary test, four
unchanged golden builds, all 1236 parity tests and Clippy with warnings denied.
Seven hardware/development probes remain ignored by default. The final explicit
clock-enable constant/refusal hardening follows the measured snapshot without
changing placement code. The complete repeat passes the same test counts and
Clippy; both final logs are retained.
The final source also rebuilds the mixed-clock scope, ungated PIN21 and
registered IO5 gate smoke inputs to their exact qualified images. Managed
release packaging and final CLI installation checks remain pending.

The corpus is four requests, including three seeds of one ten-lane design.
It does not establish performance across arbitrary designs. Timing-driven
placement weights, local refinement and general congestion-aware spreading
remain separate work. No electrical/PVT or package-wide qualification is added.

| Board/part and boot mode | Rust | Embassy | Arduino | MicroPython | Weirdo/templates | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| Diretta Q32, retained dense SRAM images | Ten hardware rounds per image passed | Unsupported AG32 adapter | Unsupported AG32 adapter | Unsupported AG32 adapter | Compiler placement change; default integration checked in the release record | SRAM only, no persistent change |
| Other supported source designs | Existing legality/timing checks retained; broader performance unmeasured | Not affected | Not affected | Not affected | No new hardware contract | Not affected |
