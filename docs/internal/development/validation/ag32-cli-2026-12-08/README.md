# Normal CLI integration and revised AG32 package

This record follows the [twelve-lane routing experiment](../ag32-wbig12-2026-12-08/README.md).
The engine now performs the connectivity-based register ordering itself and
selects twelve-register enable groups and placement priority for scarce clusters
for dense Q32 netlists with at least 2,000 LUTs. It permits 1,000 iterations
without routing improvement for this profile, within the project's existing
per-attempt deadline. Smaller designs keep the previous path. All route,
placement, timing and pre-emission checks remain enabled.

The partitioner changes JSON entry order only. Its output matches the original
board-qualified order exactly when given the fresh synthesis result. The new
regressions check cell and connection preservation, grouping of connected
registers, deterministic output and preservation of explicit placements.

`2026.12.08-r1` is a separate immutable release. Packaging uses the date portion
for archive timestamps; revision suffixes do not change timestamp parsing. Old
2026.12.07 and 2026.12.08 manifests remain registered and unchanged. The current
Diretta template selects the revised release.

The local twelve-lane probe's vendored SDK predated the `dense` setting. It was
updated from the current CLI's generated SDK, then its existing dependency lock
was refreshed without changing dependency versions. The application source and
hardware register behavior remain unchanged. Its configuration uses existing
`dense = true`, `lut_adders = true` and `route_seconds = 1800` settings.

## Source and package checks

The current CLI generated the actual twelve-lane project's request and built
from Verilog, selecting the new strategy automatically. Seed 3 passed routing,
timing and all pre-emission checks. The resulting image SHA-256 is
`52363c2eca47f36c84e64c40223fb3c0fdadbafa5d7e22f41e3a01862ce4a3ff`,
exactly matching the original qualified experiment. Ten fresh board rounds
passed with no lane, sum, step-count or CRC errors. See
[source-cli-build.txt](source-cli-build.txt),
[source-engine-build.txt](source-engine-build.txt),
[source-cli-board.txt](source-cli-board.txt) and [source-image.json](source-image.json).
This pre-publication check used an unpacked source-built engine and the earlier
release's Yosys. It did not inject a netlist or image.

All four final bundles passed a source-free copier build and produced the same
image, recorded in [host-checks.json](host-checks.json) and per-host smoke logs.
The Intel macOS run used Rosetta. Linux ARM64 and x86-64 ran in Ubuntu 22.04 and
24.04 containers with networking disabled. Both Linux binaries use no glibc
symbol newer than 2.28. macOS links only system libraries, as recorded in
[native-dependencies.txt](native-dependencies.txt).

[archives.json](archives.json) records all four release digests. Every archive
reproduced byte-identically in a second packaging run and matches the revised
CLI manifest. All 100 engine unit tests, four unchanged golden images and
1,230 parity tests passed. The CLI passed its 5 and 96-test suites, with 20
existing ignored tests. Release clippy, dependency audits and documentation
checks passed. Raw logs are [integration-tests.txt.gz](integration-tests.txt.gz),
[cli-r1-tests.txt.gz](cli-r1-tests.txt.gz), [clippy.txt](clippy.txt) and
[dependencies-r1.txt.gz](dependencies-r1.txt.gz). No dependency versions changed.
Hosted CI remains blocked by account billing; these are local checks.

## Managed release qualification

[The published release](https://github.com/weirdparts/weirdo/releases/tag/ag32-fabric-2026.12.08-r1)
was downloaded by the final CLI with source-engine, external Yosys, OpenOCD and
research overrides unset. Only the Tigard probe configuration was supplied.
The normal request selected the integrated dense flow automatically and seed 3
completed a fresh synthesis, strict route, timing checks and pre-emission
validation. The image is byte-identical to both the earlier source-CLI build
and the original qualified experiment. The SRAM runner verified the device and
running PC, and ten board rounds passed with all lane, step-count, sum and CRC
checks correct. Each round updates all twelve lanes 1,000 times in parallel.
The combinational sum readout retains its original cycle timing.

[managed-cli-build-and-board.txt](managed-cli-build-and-board.txt) retains the
download, build, upload and all ten replies.
[managed-engine-build.txt](managed-engine-build.txt),
[managed-request.json](managed-request.json) and
[managed-image.json](managed-image.json) record the exact build and image.
[published-assets.json](published-assets.json) verifies the GitHub digests against
the locally qualified archives; [reproducible.txt](reproducible.txt) records both
packaging runs. [default-init.txt](default-init.txt) records the final template,
which selects 2026.12.08-r1. [legacy-pin-build.txt](legacy-pin-build.txt) verifies
that the same CLI still builds a project pinned to 2026.12.08. The existing local
test CLI at `/tmp/weirdo-rust` was refreshed, and
[updated-local-cli-build.txt](updated-local-cli-build.txt) verifies its normal
project build without engine overrides.
[hosted-ci.txt](hosted-ci.txt) records the fresh hosted-run billing rejection.

Use the current CLI with an up-to-date vendored SDK and existing project options:

```toml
[toolchain]
version = "2026.12.08-r1"

[env.prototype.fabric]
dense = true
lut_adders = true
route_seconds = 1800
```

Then run the normal `weirdo build` or `weirdo run`. No frozen JSON, image-cache
injection or research environment flags are required. These settings describe
the qualified twelve-lane probe, not a claim that every near-full design routes.

## Reproduce the complete board project

[probe-project.tar.gz](probe-project.tar.gz) contains the exact application,
RTL, board snapshot, project settings, Cargo manifest and lock used in the final
managed run. It excludes generated files and the vendored SDK. File digests are
in [probe-project.json](probe-project.json). Use the CLI from this PR to generate
its SDK, then overlay the saved project:

```sh
weirdo init /path/to/wbig12 --board diretta --runtime rust
tar -xzf probe-project.tar.gz -C /path/to/wbig12
cd /path/to/wbig12
weirdo sync
weirdo build
WEIRDO_AG32_PROBE_CFG=ag32/agrv2k-tigard.cfg weirdo run --no-monitor
```

The final command loads SRAM through a Tigard. The firmware accepts `r` over
UART0 at 115200 baud and reports one round of twelve-lane, sum, step-count and
CRC checks. Other probes should use their own configuration. The bundle uses
the same sources already preserved in the
[original experiment](../ag32-wbig12-2026-12-08/README.md); it adds the project
configuration needed to build them without relying on local scratch files.

## Runtime impact

| Board/part and boot mode | Rust | Embassy | Arduino | MicroPython | Weirdo/templates | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| Diretta v0, AG32VF303KCU6, SRAM | hardware-passed: source CLI and managed release, ten rounds each | unsupported: no AG32 executor port | unsupported: no AG32 core | unsupported: no AG32 VM port | automatic dense placement; revised package pin; current SDK | not affected: SRAM-only checks, no persistent writes |
| Other boards and persistent boot | not affected: no HAL, ABI, clock or startup changes | not affected | not affected | not affected | existing manifests and smaller-design flow retained | not affected |
