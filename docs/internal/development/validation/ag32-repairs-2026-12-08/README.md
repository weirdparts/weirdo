# AG32 repairs and release qualification, 2026-12-08

The later [wbig12 breakthrough](../ag32-wbig12-2026-12-08/README.md) recovers two
experimental routes and passes twenty board rounds. The release results below
precede that work and remain unchanged.

The 100 MHz `wlm` streamer and the three previously failing `wbig10n` seeds now
pass. `wbig12` still has no validated route. Its required behavior remains twelve
parallel xorshift updates and the original combinational sum readout, with no
extra busy interval. No serialized-sum rewrite was accepted.

This follows the [original placement run](../ag32-placement-2026-12-08/README.md).
Its 42/45 baseline and 43/45 candidate results are historical measurements of
frozen inputs. The new streamer uses changed RTL, so this record does not claim
a fresh 45/45 corpus result or a clean build-speed comparison.

## Engine changes

The first four HeAP variants retain their previous settings. After a router2
stall, a seed can try up to eight additional deterministic placement streams
with beta 0.5. A placement or packing failure does not trigger those extra
routing retries. Automatic processor-cone narrowing also recognizes the earlier
free-slice diagnostic; explicit cone depth remains authoritative. Routing
admission, timing acceptance, post-route audits and image validation remain in
force.

Dense area mapping retains native register enables after memory lowering. Other
memory builds keep the existing data-enable restart. This lets the original
`wbig12` pack into 2,104 of 2,112 slices, but packing alone does not establish
that it can route. Equivalent explicit-register and sum variants reached about
2,050 slices and still stalled. A later counter rewrite also failed placement;
[wbig12-counter-rejected.txt](wbig12-counter-rejected.txt) preserves that failure.
No candidate `wbig12` RTL is promoted or loaded onto the board.

Concurrent builds exposed a separate cache bug: emitting several device
profiles could prune a database while a long-running placement still used it.
Each builder now holds shared leases on its databases. Pruning takes an
exclusive lease and skips active views, retaining the eight recent views plus
any active older ones. The regression covers two readers and deletion only
after both release their leases. Lease files remain beside the directories so
pruning cannot replace the lock inode.

## Dense seed recovery

The input is the frozen `wbig10n` design from the original corpus. Only seeds 3,
4 and 7 were rerun. [seed-3.json](seed-3.json), [seed-4.json](seed-4.json) and
[seed-7.json](seed-7.json) record executable, input and image digests.

| Seed | Full build | Wall seconds | Board rounds |
| --- | --- | ---: | ---: |
| 3 | passed | 3203.487 | 10 passed |
| 4 | passed | 2931.798 | 10 passed |
| 7 | passed | 1260.593 | 10 passed |

These builds ran alongside other experiments on an Apple M4. Their elapsed
times do not measure a speed improvement. Earlier seeds 1, 2, 5, 6 and 8 passed
with the previous engine; this is additional coverage, not a new eight-seed
sweep of the release.

For hardware tests, the actual project's generated Verilog matched the frozen
input after normalizing only the held-lane helper module name. Pin constraints
and normalized build requests matched exactly. Each validated seed image was
copied into that matching project's cache and loaded with the normal SRAM
runner. The upload driver aborts on failure. Ten rounds per image each checked
1,000 simultaneous lane updates, all ten states, their sum and a 256-word CRC
against software. Every error count was zero. Logs are
[seed-3-board.txt](seed-3-board.txt), [seed-4-board.txt](seed-4-board.txt) and
[seed-7-board.txt](seed-7-board.txt). The corresponding `seed-N-build.txt` files
retain the full-build diagnostics.

## Streamer at 100 MHz

The [streamer probe](../../firmware/ag32-streamer/README.md) replaces the
32-bit `source + done*4` critical path with an incrementing address register and
four eight-bit next-address sections. The existing read/write phases allow
registered carries to settle. Active transfers and completion cycles match the
reference. Inactive HTRANS addresses can differ; configuration writes are
supported while idle.

The comparison passed 156,835 clocks across 100 transfers with waits, errors,
address wrap and counter wrap. See [wlm-simulation.txt](wlm-simulation.txt).
The packaged build passed the strict 100 MHz target. Its final reports are
106.86 MHz for fabric and 185.32 MHz for processor lanes in
[wlm-packaged-build.txt](wlm-packaged-build.txt). Ten 64-word board transfers
returned `00000040` in [wlm-packaged-board.txt](wlm-packaged-board.txt).
[wlm-image.json](wlm-image.json) records the image digest.

[wlm-digital.csv](wlm-digital.csv) is the earlier Logic Pro capture at 100 MS/s
on IO11 and IO12, channels 5 and 6. The two observed bits repeat 0, 1, 2, 3 for
all 64 writes. [verify-stream.py](verify-stream.py) checks that sequence. The
capture verifies those two bits, not every bit of the 32-bit bus word.

## Packaged engine

Release `ag32-fabric-2026.12.08` includes Yosys 0.71 and device data for macOS
ARM64/x86-64 and Linux ARM64/x86-64. [archives.json](archives.json) records the
four archive digests pinned by the CLI's 2026.12.08 manifest. New Diretta
projects select that manifest; older pins keep their previous artifacts.

All four final bundles built the same frozen 200/50 MHz copier input and
produced the same image digest. See [packaged-checks.json](packaged-checks.json)
and the per-host smoke logs. The Intel macOS test used Rosetta, Linux x86-64
used Ubuntu 24.04 and Linux ARM64 used Ubuntu 22.04 containers with networking
disabled. No external Yosys or source engine was supplied. The macOS executable
links only system libraries; Linux builds target glibc 2.28.

All four archives reproduced byte-identically after a test-module-only source
move. Archive timestamps use UTC so packaging does not depend on the shell's
timezone. Yosys builds also accept an explicit JOBS limit.

The 248 MHz PWM board capture used the earlier packaged candidate with the same
PWM implementation. [pwm-packaged-board.txt](pwm-packaged-board.txt) records
2400/600 register readback. [pwm-packaged.csv.gz](pwm-packaged.csv.gz) contains
17,336 periods sampled at 250 MS/s on IO14, channel 4. Mean period and high time
are 2399.950933 and 599.956874 nominal fabric ticks. The roughly 20 ppm offset is
consistent with the board oscillator. This is 248 MHz counter resolution, not
a 248 MHz output waveform. The conservative timing model still requires the
explicit `allow_timing_failure` opt-in for this probe.

[checks.txt](checks.txt), [clippy.txt](clippy.txt), [parity5.log.gz](parity5.log.gz),
[cli-tests.log.gz](cli-tests.log.gz) and [dependencies.log.gz](dependencies.log.gz)
record software checks. Engine unit tests, four unchanged golden images, all
1,230 parity tests, CLI tests, release clippy and dependency audits passed.
GitHub Actions could not run because the account's billing limit blocked jobs;
these packages were built and checked locally. No dependency versions changed.

## Managed download and board checks

The release is published at
[ag32-fabric-2026.12.08](https://github.com/weirdparts/weirdo/releases/tag/ag32-fabric-2026.12.08),
from source commit `e85de2d`. With `WEIRDO_AG32_FABRIC`, `AG32_FABRIC_YOSYS` and
`WEIRDO_AG32_OPENOCD` unset, the current CLI downloaded the pinned native bundle,
rebuilt both probes and loaded them through the managed OpenOCD. Only the
Tigard probe configuration was supplied. Generated Diretta init output pins
2026.12.08, as recorded in [init-release.txt](init-release.txt).

[wlm-managed-board.txt](wlm-managed-board.txt) includes the download URL, checked
SRAM upload and ten successful 64-word transfers. Its image matches the earlier
qualified final package exactly. [wlm-managed-digital.csv](wlm-managed-digital.csv)
checks another complete 64-value sequence on the two observed pins. Verify it
with `python3 verify-stream.py wlm-managed-digital.csv` from this directory.

[pwm-managed-board.txt](pwm-managed-board.txt) records a successful 248 MHz PWM
boot and 2400/600 readback. This image also matches the earlier captured package
exactly. The fresh [pwm-managed.csv.gz](pwm-managed.csv.gz) capture at 250 MS/s
contains 27,737 complete periods. [pwm-managed.json](pwm-managed.json) reports
2399.949531 nominal ticks per period and 599.963302 ticks high. Every period
occupies one of two adjacent 4 ns sample bins. The timing-failure opt-in remains
required. [managed-checks.json](managed-checks.json) records exact image and
input digests, with full `wlm-managed-build.txt` and `wpwf-managed-build.txt`
build diagnostics alongside it.

## Runtime impact

| Board/part and boot mode | Rust | Embassy | Arduino | MicroPython | Weirdo/templates | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| Diretta v0, AG32VF303KCU6, SRAM | hardware-passed: streamer and three dense images | unsupported: no AG32 executor port | unsupported: no AG32 core | unsupported: no AG32 port | 2026.12.08 package and generated pin; CLI checks passed | not affected: SRAM load only, no persistent writes |
| Diretta v0, AG32 flash | not affected: no startup, HAL, ABI or flash changes; no new flash hardware qualification | unsupported | unsupported | unsupported | fabric package selection only | not affected: existing SWD erase recovery |
| Other boards and custom runtimes | not affected: no board resolver or runtime changes | not affected | not affected | not affected | old manifests unchanged; default AG32 init pin updated | not affected |

The next `wbig12` check is a complete legal route and post-route validation of
an implementation with the original cycle behavior, followed by the unchanged
12-lane board comparison. More slices fitting or simulation passing alone does
not close it.
