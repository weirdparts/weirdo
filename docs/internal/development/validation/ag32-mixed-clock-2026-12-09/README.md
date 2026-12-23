# Mixed physical clock timing correction

Release 2026.12.09-r1 can hide a failed target when system and core clocks use
the same logical net. Its endpoint selection compares absolute physical Fmax.
A system path limited to 149.25 MHz at a 100 MHz target can displace a core
path limited to 175.44 MHz at a 200 MHz target. The resulting report passes
although the core path fails. `mixed-clock-before.log` records the regression.
R1 is now a prerelease with this issue in its release notes. Its assets and
manifest remain unchanged.

R2 selects the lowest achievable-frequency/target ratio, first within each
launch/capture pair and then across the pairs sharing a logical clock. It
prints the limiting domain's actual Fmax and actual target. It does not claim
to enumerate every physical domain separately. Normalized physical setup and
capture-cycle accounting retain their R1 behavior.

Source-specific multicycle rules also check physical clock rates. Matching
launch and capture groups must each have one rate, and those rates must agree.
Launch arcs carry the system/core rate even on registers whose capture timing
is excluded. The check applies when a rule matches, including when a larger
destination-wide exception already supplies all its extra cycles. False paths
remain permitted across clock rates. Ambiguous groups are refused.

Regressions cover both limiting domains at four targets, with and without
source/capture grouping, plus same-net clock-rate crossings with one, two and
four cycles beneath an existing four-cycle destination budget. Production
slice tests check launch rates for ordinary, multicycle and untimed registers.

## Verification

Host checks passed 116 unit tests, four unchanged golden images, all 1,234
parity tests and engine release clippy. Five engine hardware tests remain
ignored. The final CLI passed five library and 97 command tests, with twenty
integration tests ignored, plus release clippy. Dependency checks passed all
locks with their pre-existing yanked-version warnings. Documentation built all
48 pages with valid links. Hosted CI remains blocked by billing.

All four R2 packages rebuilt the source-qualified multicycle scope image
`adfc283ca644d6a98ef1f38cf1e1504a5068a8ee0f4d75acbf06aae9b0c999ec`.
Mac ARM ran natively, Mac x64 under Rosetta, and Linux ARM/x64 in Ubuntu 24.04
containers. Every engine was then forcibly cleaned and recompiled, retaining
dependency caches, and its archive reproduced byte-identically. The scripts,
per-host logs, digests and published GitHub digests are retained. These are
same-machine reproducibility checks, not independent-builder attestations.
Engine source is `32def35998a40d362bd8875bd27fd3e328f046f5`.

The fresh managed CLI generated a new Diretta Rust SDK with the R2 default pin.
Engine, external Yosys and OpenOCD overrides were unset for all six projects.
The initial managed install ran out of scratch disk while unpacking, before
upload. Its failed log is retained. Completed compilation artifacts were
cleared, and the retry downloaded and installed the published archive.

Three 10 MHz PWM/scope projects passed 60 acquisitions across the baseline,
source-specific multicycle and false-path variants. The expected 3/7-tick
waveform, sampled runs and post-trigger length matched. A 200/100 MHz split
project passed ten rounds each of clock identity, measured counter/CPU ratio,
bus patterns, RAM and repeat-read stability. Its final routed report selects
106.08 MHz at the core target of 100 MHz; processor lanes separately pass
223.21 MHz at 200 MHz.

The opposite split direction, 124/248 MHz PWM, read back 2,400/600 ticks twice.
Logic Pro sampled IO14 on channel 4 at 250 MS/s with the 3.3 V logic setting.
Across 12,399 periods the mean was 2,399.9508 nominal ticks, and the mean high
was 599.9311. All periods and high widths occupied two adjacent 4 ns bins.
The small period offset matches the board oscillator offset seen previously.
The conservative routed model still reports 187.53 MHz against 248 MHz. This
probe retains `allow_timing_failure = true`; hardware operation does not turn
that result into timing closure or electrical qualification.

A fresh managed wbig12 build selected seed 3 and reproduced the qualified image
`52363c2eca47f36c84e64c40223fb3c0fdadbafa5d7e22f41e3a01862ce4a3ff`
exactly. Its generated top-level Verilog also matches the R1 input byte for
byte. Ten rounds of 1,000 parallel updates per lane passed all lane-state,
original combinational-sum and CRC checks with zero errors. The board now runs
this normal 10 MHz image, with the fabric console responding.

[Release R2](https://github.com/weirdparts/weirdo/releases/tag/ag32-fabric-2026.12.09-r2)
is promoted and is the new generated-project default. R1 remains a prerelease
with its known issue documented. Older assets and manifests are
unchanged. No HAL, ABI, runtime startup, linker or persistent path changed.

## Reproduce a project

With the updated CLI, create a Diretta Rust project for its vendored SDK, then
overlay one of the supplied `*-project.tar.gz` bundles, run `weirdo sync` and
`weirdo run --no-monitor`. For this bench the debugger selection is
`WEIRDO_AG32_PROBE_CFG=ag32/agrv2k-tigard.cfg`. The check scripts retain the
bench's absolute paths and UART port; adapt those when replaying elsewhere.
The manifests identify the exact image printed by each upload command.

`wsplit` accepts `k` for the 200 MHz system identity, `f` for the fabric-counter
and CPU-cycle deltas, `b` for word/complement comparisons, `m` for RAM patterns
and `d` for repeat-read stability. All error outputs are zero. `wpwf` starts
the fixed PWM automatically. The scope checker sends `1` and `3` for its two
sample spacings. Saved PWM and UART-pin captures permit checking the digital
results without hardware.

## Runtime impact

| Board/part and boot mode | Rust | Embassy | Arduino | MicroPython | Weirdo/templates | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| Diretta Q32 SRAM | hardware-passed: scope variants, 200/100 stress, 124/248 PWM and original-cycle wbig12 | unsupported: no AG32 executor | unsupported: no AG32 core | unsupported: no AG32 VM | hardware-passed: R2 download, fresh generated SDK and six project builds | not affected: SRAM only |
| Q32 persistent boot | not affected: host timing analysis only | unsupported | unsupported | unsupported | shared build analysis; no new persistent claim | unchanged |
| L48/L64/L100 | no new silicon claim; no boards available | unsupported | unsupported | unsupported | existing package limits retained | not affected |

Only Diretta Q32, Tigard, Logic Pro and Nordic power analysis are available.
These checks do not establish fast analog, package-wide or voltage/temperature
qualification. The pin-clock vendor witness has its own [record](../ag32-clock-oracles-2026-12-09/README.md).
