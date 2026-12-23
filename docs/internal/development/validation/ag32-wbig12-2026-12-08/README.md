# Twelve-lane routing breakthrough

`wbig12` now has two strict, timing-passing routes and two board-passing images.
Both images passed ten rounds of the unchanged twelve-lane comparison firmware.
Each round performs 1,000 simultaneous xorshift updates per lane, checks every
lane, reads the combinational sum and compares a 256-word serial CRC against
software. All error counts are zero. No sum pipeline, busy interval or serialized
lane update was introduced.

## What changed

The default native-enable packer fills each tile with sixteen registers from
one enable group. The experimental `AGRV2K_SHARED_CONTROL_CHUNK=12` instead packs
twelve at a time, leaving room beside the registers for their associated logic.
The original sixteen-register behavior remains the default.

Smaller groups initially failed legalization. HeAP's largest-cluster-first order
starved an exceptional one-register enable group with only six legal tiles.
`AGRV2K_HEAP_SCARCITY=1` counts legal placements for cluster roots and prioritizes
those with fewer choices before the large unconstrained groups. It changes queue
priority, not cluster membership, region checks, legal placement or routing
admission. The normal priority remains unchanged when the flag is absent.

Together these changes reduced congestion from hundreds of conflicting wires
to one, then to zero when the first route continued past the exploratory
800-iteration cutoff. No new routing edges or timing exceptions were admitted.

## Inputs and qualification

[mix.v](mix.v) is an explicit-register rewrite of the original array implementation
in [reference.v](reference.v). Both keep the original combinational sum. The
[tb.v](tb.v) comparison passed 5,000 clock cycles and 160,000 register comparisons,
including all register addresses after each update. See
[equivalence.txt](equivalence.txt). The full generated [top.v](top.v) and
[board.pcf](board.pcf) match the actual board project exactly after normalizing
only the held-lane helper module name.

[attempt.json.gz](attempt.json.gz) preserves the synthesized, qualified netlist
used for routing. A prior connectivity-based ordering of the flip-flop entries
is retained in this snapshot; it changes no cells or connections. This ordering
is not yet integrated into the normal build driver. A fresh synthesis produced
the same 2,657 cells and connections, differing only in entry order and source
path attributes; see [fresh-synthesis-check.txt](fresh-synthesis-check.txt). [attempt.meta.json](attempt.meta.json)
records the complete graph profile and options. Its absolute paths are historical
host paths. The graph is the existing strict native-enable profile, with no data
or edge-table changes.

| Image | Router iterations | Architecture failures | Board rounds |
| --- | ---: | ---: | ---: |
| [extend.bin](extend.bin) | 907 | 0 | 10 passed |
| [ripup.bin](ripup.bin) | 1213 | 0 | 10 passed |

Both pass the strict 10 MHz target. The first reports 39.79 MHz for the fabric
clock and 16.90 MHz for processor lanes after route finalization.
[digests.json](digests.json) records image and routed-netlist digests. Raw routing
logs are [extend-pnr.txt.gz](extend-pnr.txt.gz) and
[ripup-pnr.txt.gz](ripup-pnr.txt.gz).

Both routed netlists then passed the same pre-emission special-route, carry,
clock, MCU endpoint and congestion-marginal checks used by the builder.
[qualify-route.rs](qualify-route.rs) calls those production validators and the
production bitstream generator. [extend-qualify.txt](extend-qualify.txt) and
[ripup-qualify.txt](ripup-qualify.txt) record success and 99,944-byte images.
The helper takes routed JSON, output BIN, data directory, device database and
metadata JSON paths as its five arguments.

The exact matching project cache received each qualified image, then the normal
SRAM runner loaded it through the released 2026.12.08 OpenOCD and Tigard. Cache
preparation deliberately stopped synthesis; this was qualified-image reuse,
not a claim that the normal CLI selected these images itself. A failed initial
upload setup stopped before accessing hardware because the old project pin had
no OpenOCD package; supplying the released OpenOCD resolved it. The upload driver
aborts on any upload failure. [extend-board.txt](extend-board.txt) and
[ripup-board.txt](ripup-board.txt) record successful runs of the unchanged
[firmware.rs](firmware.rs).

## Repeat the routing experiment

Build `agrv2k-pnr` from this source. Decompress `attempt.json.gz` beside a copy of
`attempt.meta.json`, keeping the shared basename `attempt`. Update its chipdb
command argument and `AGRV2K_SPECIAL_ROUTE_DEVDB` to the strict native-enable
database on the host, and `AGRV2K_DATA` to this source's chipdb directory. Then:

```sh
AGRV2K_SHARED_CONTROL_CHUNK=12 AGRV2K_HEAP_SCARCITY=1 \
  agrv2k-pnr --meta attempt.meta.json --write routed.json \
  --router2-max-iter 4000 --set router2/stallIterations=1000
```

The second route additionally sets `router2/fullRipupMaxUsers=32`,
`router2/forcedRipupMaxCrit=1` and `router2/fullRipupAfter=4`. All final checks
remain enabled. The frozen netlist makes the result repeatable without relying
on a particular synthesis iteration order.

The experiment above preceded normal build integration. The immutable
2026.12.08 package does not include it; the
[normal CLI and revised-release record](../ag32-cli-2026-12-08/README.md) describes
its integration into the automatic dense-design flow and 2026.12.08-r1 package.
The frozen snapshots here retain the original experiment's inputs and results.

## Regression checks

All 98 unit tests, four unchanged golden images and 1,230 parity tests passed.
Release clippy with warnings denied, Markdown links and the 48-page docs build
also passed. See [checks.txt](checks.txt), [regressions.txt.gz](regressions.txt.gz)
and [clippy.txt](clippy.txt). These checks cover the original opt-in experiment; the follow-up records automatic selection.

## Runtime impact

| Board/part and boot mode | Rust | Embassy | Arduino | MicroPython | Weirdo/templates | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| Diretta v0, AG32VF303KCU6, SRAM, 10 MHz | hardware-passed: two images, twenty rounds | unsupported: no AG32 executor port | unsupported: no AG32 core | unsupported: no AG32 VM port | historical frozen-netlist experiment; normal CLI integration recorded in follow-up | not affected: SRAM only; no flash or option-byte writes |
| Other boards, persistent boot and runtimes | not affected: opt-in placer changes, no HAL/ABI changes | not affected | not affected | not affected | default packing and release manifests unchanged | not affected |
