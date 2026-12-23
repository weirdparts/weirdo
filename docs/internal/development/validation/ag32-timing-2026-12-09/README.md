# Source-specific timing and target-independent Fmax

R1 is now a prerelease with a known split-clock reporting issue. It selects
by absolute physical Fmax when different physical rates share a logical clock,
which can hide the faster domain's failure. The R1 logs below retain their
original qualification scope. Do not use R1 to qualify split-clock timing.
The [R2 correction and verification](../ag32-mixed-clock-2026-12-09/README.md)
are recorded separately.

The source engine now accepts `[[fabric.timing.paths]]` with `from` and `to`
core names and exactly one of `multicycle` or `false_path = true`. The shared
resolver validates both core names and the CLI sends resolved instance names
through the typed request. Unknown fields, zero cycles, conflicting actions
and duplicate pairs fail before synthesis.

The timing graph keeps launch and capture register groups separate. That lets
one source's exception coexist with an ordinary path into the same input,
and preserves another destination fed by that source. Nested destination
exceptions, including the PWM register budgets, retain their existing cycles.
False paths exclude matching setup and hold checks. Multicycle constraints
require a shared physical clock. Other clock crossings need separate phase
modeling and are refused for this setting.

Fmax uses physical arrival and setup delay divided by allowed capture cycles.
Physical setup stays separate from the target-period adjustment, including for
very large multicycle counts. The limiting endpoint is selected after this
normalization. Split clocks report their own rate and target. Opposite-edge
paths retain the half-cycle budget. Worst-corner delay numbers and routing
admission are unchanged.

## Validation

Unit tests exercise mixed launches into one input, another destination on the
same source, hold violations from different launches, unrelated clocks,
positive/negative configuration cases, target invariance, split clocks,
opposite edges and a billion-cycle budget. Production slice timing tests also
check physical setup, cycle count and actual clock rate separately.

The full suite passed 114 unit tests, four unchanged golden images and 1,234
parity tests. Five engine hardware tests remain ignored in the host suite.
The shared resolver passed 55 tests, and CLI suites passed five and 97 tests,
with twenty integration tests ignored. Engine and CLI release clippy passed.
The dependency audit passed all locks with the pre-existing yanked-version
warnings retained in its log. Hosted CI remains blocked by billing.

A normal source CLI build loads three PWM-to-scope projects on Diretta Q32 at
10 MHz. They use a baseline, a source-specific two-cycle rule, and a
source-specific false path from `dim` to `la`. The logs confirm one matching
launch/capture group in each exception build. Each project passes ten captures
at one sample per clock and ten at one per three clocks. Assertions check the
post-trigger length and the 3/7-tick waveform or its expected sampled runs.
This proves functional integration at 10 MHz, not a high-speed electrical limit.

`timing-board-qualified.log` records the 60 successful acquisitions and
`manifest.json` identifies the exact uploaded images. The checker reads the
image reported by the upload command. Earlier bench trials accidentally scanned
old cache entries; those failed validation-script runs are not qualification.
The engine was copied to an immutable local snapshot before this final run.

## Packaging

[Release 2026.12.09-r1](https://github.com/weirdparts/weirdo/releases/tag/ag32-fabric-2026.12.09-r1)
contains these changes for all four supported hosts. Each bundle rebuilt the
source-qualified multicycle scope design with seed 3 and produced the identical
`adfc283ca644d6a98ef1f38cf1e1504a5068a8ee0f4d75acbf06aae9b0c999ec`
image. All four archives reproduced byte-identically. After a parallel attempt
hit the scratch disk limit, the remaining reproduction checks ran sequentially.
`timing-archives.json`, `timing-host-checks.json` and
`timing-reproducible.json` preserve the results.

The CLI downloaded the published package. Three fresh project bundles passed
60 acquisitions with engine, external Yosys and OpenOCD overrides unset.
`timing-managed-board-fixed.log` records the final run. The new default template
selects `2026.12.09-r1`. Older manifests and release assets are unchanged.
Create a Diretta Rust project with the updated CLI for its SDK, then overlay a
`*-managed-project.tar.gz` bundle and run `weirdo sync` and `weirdo run --no-monitor`.
Older vendored SDK snapshots do not recognize the timing-path schema.

A fresh managed `wbig12` build selected seed 3 and reproduced
`52363c2eca47f36c84e64c40223fb3c0fdadbafa5d7e22f41e3a01862ce4a3ff`,
the previously qualified image. Ten rounds each performed 1,000 parallel
updates per lane and checked all lane states, the original combinational sum
and CRC, with zero errors. Its build/board logs and bundle are retained here.

Concurrent first installs exposed a host CLI race while publishing the same
release-view directory. `install-race-before.log` preserves that failed run,
which stopped before its upload. Lazy fabric and OpenOCD installs now acquire
the same release-view lock as toolchain setup and retain the shared store lock
against pruning. A regression runs eight concurrent callers through the real
installer with a verified local archive and checks both complete views.
The final CLI suites and clippy passed after this repair. The FPGA packages
themselves are unchanged by the host installer fix.

## Runtime impact

| Board/part and boot mode | Rust | Embassy | Arduino | MicroPython | Weirdo/templates | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| Diretta Q32, SRAM at 10 MHz | hardware-passed: PWM/scope baseline and two exception variants | unsupported: no AG32 executor | unsupported: no AG32 core | unsupported: no AG32 VM | hardware-passed: managed R1 download, three scope projects and wbig12; concurrent-installer regression | not affected: SRAM only |
| Q32 persistent boot | not affected: no HAL/startup or image-format changes | unsupported | unsupported | unsupported | build constraints shared; no new persistent claim | unchanged |
| L48/L64/L100 | no new physical qualification; boards unavailable | unsupported | unsupported | unsupported | existing package limits retained | not affected |

The host installation lock is shared with other toolchains. Its order and
lifetime match the previous setup path; the new coverage concerns lazy AG32
packages. This changes no on-device runtime, HAL, ABI, startup or recovery path.
