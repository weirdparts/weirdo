# R2 full-word RAM policy release

R2 packages the [read-policy correction](../ag32-read-policies-2026-12-10/README.md)
and the source-engine automatic RAM placement, spatial spreading and timing-aware
compaction updates. The CLI default and generated Diretta project pin advance
to `2026.12.10-r2`. Every older manifest and release archive remains unchanged.
R1 release notes identify its reproduced write-first/no-change bug and point to
R2. This is a prerelease; GitHub Latest remains December 9 R2.

## Package qualification

The four host engines are independently recompiled from the corrected source,
then recompiled again after cleaning the engine crate. Both deterministic
archives must match byte-for-byte. Each unpacked archive runs its own bundled
Yosys and regenerates seven reference images: Scope, PIN21 clock, registered
IO5 gate, masked RAM, registered full-word RAM, write-first and no-change.
Mac x86-64 runs under Rosetta; both Linux architectures run in Ubuntu 24.04
containers. Linux links against glibc 2.28, and both ELF symbol-version checks
confirm that floor. All four executables report R2. Each archive's 287 data
files match the source bytes and share the same complete data-tree digest.
This exercises all four executables, rather than assuming a cross-build runs.

Scope and registered full-word RAM images changed after real re-synthesis.
Their replacements passed hardware checks before accepting new reference
digests. The source correction record retains those observations, alongside
the direct18 and word16 golden replacements. The archive checker now builds
masked, write-first and no-change RAM and compares the qualified images.

`qualification.json` records all four archive digests and all 28 image digests.
`reproduced.json`, per-host logs and retained reference inputs/images document
the independent rebuilds. Published archive and checksum assets are checked
against the qualified local files. No old release assets are replaced.

## Normal CLI and hardware

The tested CLI initializes a fresh Diretta project with the R2 pin. Development
SDK, synthesis, engine and routing overrides are cleared. The shared tool store
reuses identical managed Rust/OpenOCD artifacts, and downloads the new published
fabric package. Source files and firmware are retained separately for each
phase, although one project reuses its ordinary Rust host build cache.

Write-first and no-change each pass ten requests of 55296 comparisons with zero
errors. Their images match the source-qualified CPU probes exactly. The same
project is then changed to the original `wbig12` workload. Real synthesis and
the downloaded engine reproduce the original RTL digest and qualified image
`52363c2eca47f36c84e64c40223fb3c0fdadbafa5d7e22f41e3a01862ce4a3ff`.
Ten requests pass 1000 parallel twelve-lane updates each, checking all lanes,
the immediate combinational sum and CRC with zero errors. The board is left
running this workload. All uploads are SRAM only.

All 782 vendored SDK files in each phase are compared byte-for-byte with the
repository source at CLI commit `932b72e`. The engine release comes from
`1228dfb`. Five CLI library tests, 97 command tests and 56 board-configuration
tests pass; 20 existing command tests remain ignored. Host AG32 dispatch, SDK,
relocation and refusal checks pass with a stand-in engine/probe. Release Clippy
passes with warnings denied. All 15 dependency audits, formatting, Markdown
links and the 48-page documentation build pass.

The final formatting follow-up changes only an unused SDK parity test's layout.
The tested CLI and its exact SDK snapshot remain identified by `932b72e`.

Hosted CI did not start. Its annotations report failed account payments or a
spending limit, retained in `hosted-ci.json`. Local and container checks are the
qualification evidence; no hosted CI pass is claimed.

Run `python3 check-results.py` here for offline image, serial,
qualification, manifest and SDK-digest consistency checks.

## Runtime and qualification limits

| Board/part and boot mode | Rust | Embassy | Arduino | MicroPython | Weirdo/templates | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| Diretta Q32 SRAM, exact x18 Port-A policies at 10 MHz | Hardware-passed through downloaded R2 | Unsupported AG32 adapter | Unsupported | Unsupported | Default pin, bundled SDK and two fresh builds checked | SRAM only, unchanged |
| Diretta Q32 SRAM, original-cycle wbig12 | Hardware-passed, unchanged RTL and fabric | Unsupported AG32 adapter | Unsupported | Unsupported | Real fresh R2 synthesis/build/run | Unchanged |
| Other packages, RAM modes, clocks and boot modes | No new qualification | Unsupported AG32 adapter | Unsupported | Unsupported | Existing admission retained | No new qualification |

No HAL, ABI, startup, runtime adapter or persistent recovery change. Port-B
hardware writes, startup memory contents, cross-port collisions, general clock
routing and other [roadmap gaps](../../firmware/ag32-toolchain/roadmap.md) remain
open. The available hardware is Diretta Q32, Tigard, Logic Pro8 and Nordic PPK2.
Package-wide electrical/PVT qualification and faster edge measurements remain
unavailable on this bench.
