# Timing refresh after moving a placed cluster

During timing-aware tile compaction, the AG32 placer reruns constrained static
timing after each cluster move it accepts. When a move changes arc criticality,
the placer recomputes the baseline score for the next candidate. Each trial
still has to satisfy placement legality, packing and timing costs before the
placer can accept it.

Each paired run below starts with the same synthesized netlist, placement
options and routing graph. The baseline holds criticalities fixed. The
candidate refreshes them after each accepted move. The successful pairs
emitted identical fabric bytes and had the same routed timing. These runs
establish when the weights change. They show no gain in achievable frequency.

| Dense placement | Accepted moves | Refreshes that changed weights | Paired outcome |
| --- | ---: | ---: | --- |
| Ten lanes, seed 7 | 8 | 1 | Both routed, 129 occupied tiles reduced to 128 |
| Ten lanes, seed 3 | 9 | 1 | Both routed, 125 occupied tiles reduced to 121 |
| Twelve lanes, timing compaction enabled | 2 | 1 | Both routed, 131 occupied tiles |
| Seed 4 using the seed-7 placement options | 8 | 0 | Both reached the 240-second timeout |
| Seed 4 feedback retry, timing compaction forced | 9 | 2 | Both stalled on X14Y3_IMUX35 before the router change below |

Each of the three routed candidate images passed ten rounds of 1,000 updates
on the Diretta Q32. The twelve-lane design retains parallel lane updates and
its original sum readout timing. The ordinary twelve-lane placement also
reproduced the qualified image with SHA-256 beginning `52363c2e`.

## Seed 4 through the package

The local Apple Silicon package rebuilt the original ten-lane seed-4 request
using its normal retry order. The first placement failed. The second met the
10 MHz target, with 45.49 MHz reported for the fabric clock and 18.35 MHz for
the processor lanes. Its 99,944 bytes match the earlier qualified seed-4
image. It passed ten rounds of 1,000 updates on the board, followed by ten
rounds on the restored original twelve-lane image. The request, generated
image, full build log and UART records are in `normal-seed4/`.

## Recovering the single contested wire

The two nets contending for X14Y3_IMUX35 can both route on the same placement.
Setting `NPR_FORCED_MAX_CRIT=1.01` for a controlled reroute let the router
move timing-critical connections in the tiles affected by congestion. That
route finished in 529 iterations. Disabling neighbouring rip-ups instead
left multiple wires contested.

The source engine now makes this decision automatically in timing-driven
tile compaction. If a placement stalls with exactly one wire shared by two
nets, before any architecture bind failure, it retries the same placement
and RNG stream once with timing-critical neighbours movable. Locked pre-routes,
the original attempt deadline, route legality and final timing checks still
apply. Explicit criticality overrides and iteration limits retain their
original behavior.

In `auto-single/`, the default router detected the stall after 682 iterations.
Its retry reproduced the 529-iteration control image byte for byte. The
finished route passed a 10 MHz target for both the fabric clock (46.18 MHz
model result) and the processor lanes (18.08 MHz). Both the controlled and
automatic images passed ten board rounds of 1,000 parallel updates. The
seed-7 placement options on seed 4 had broad congestion. Even a forced
critical reroute there stalled with many wires still contested.

The local Apple Silicon archive rebuilt with the automatic retry also passed
the eleven bundled-Yosys RAM smoke builds. Its normal ten-lane seed-4 build
took the original two-attempt path, reproduced the qualified bytes, and
passed ten rounds before the board was restored to wbig12. The final package
checksum, build log and board records are in `packaged-retry4/`.

## Verification and replay

Run `python3 verify.py` here to check the recorded images and results. To
repeat an individual placement, pass its directory name, a directory with
the two engine binaries, the strict-PCF device database and a new output
directory to `python3 replay.py`. Use the fixed-weight placer at `63158ff` for the baseline cases and
`737e631` for the original refresh-only cases. The driver reads the retained
synthesis snapshots and rewrites the device database paths for the local run.
The [graph manifest](../ag32-timing-compaction-2026-12-10/graph-files.json)
identifies the database files. The ten-lane board firmware is in the
[earlier hardware record](../ag32-feedback-2026-12-10/hardware/wbig10n-seed7/).
