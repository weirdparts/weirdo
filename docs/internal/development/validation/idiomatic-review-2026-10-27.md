# Idiomatic Rust changes, 2026-10-27

These checks cover the changes described in [the review](../idiomatic-review.md).
No firmware was uploaded, no flash was written, and no serial port was opened
during this work. The board still has its previously tested firmware.

## Automated checks

- `sh scripts/check.sh` completed successfully. It covers formatting, host
  tests, Clippy with warnings denied, both supported chip configurations,
  firmware cross-builds, custom board generation, documentation and examples.
  The graphics simulator matched the upstream rendering pixel for pixel.
- The custom board checks include swapped touch reset/interrupt pins, alternate
  buses, display geometry and formats, custom linking, invalid configuration
  rejection and generated applications moved to another directory before build.
- `sh scripts/check-dependencies.sh` passed advisories, bans, licenses and
  sources for all five workspaces. Existing duplicate-version warnings remain.
  The host-only `option-ext` 0.2.0 MPL exception is scoped to that exact version;
  see [dependency policy](../dependencies.md).
- Dependency boundary checks passed. The CLI does not depend on the NOR driver
  or embedded HAL traits, and the flash protocol crate has no dependencies.
- After the full suite, the GT911 initialization call was restored to its
  original position after PSRAM setup and the UI delay. The final interactive
  image was rebuilt and its release Clippy check passed with warnings denied.

Local logs are `/tmp/weird-hal-review-final-check.log`,
`/tmp/weird-hal-review-audit.log`, `/tmp/weird-hal-review-boundaries.log`,
`/tmp/weird-hal-review-final-image.log` and
`/tmp/weird-hal-review-final-ui-clippy.log`. These temporary paths are evidence
from this workstation, not files required to build the project.

## Final firmware size

`weirdo --env q343-flash build` produced a 15,888-byte AIC image.
Its SHA-256 is
`eacf2b9f07861e14ae3f78be5edef346041e2b0cf8b21794dd673a4a3a90bf99`.

The ELF symbols are:

| Symbol | Address |
| --- | --- |
| `__image_end` | `0x30046d54` |
| `__bss_end` | `0x30046f88` |
| `__stack_bottom` | `0x30047000` |
| `__stack_top` | `0x30048000` |

There are 120 bytes between static allocation and the reserved 4 KiB stack.
This checks the linker budget, not maximum runtime stack usage.

## Upstream runtime experiment

The project now uses maintained `riscv` 0.16.1 for single-hart critical sections.
It does not depend on `riscv-vt` or `riscv-rt`.

An isolated `riscv-rt` 0.18.0 adapter was built in
`/tmp/weird-hal-riscv-rt.zJWF91`, with output in
`/tmp/weird-hal-riscv-rt-probe-target`. Its enabled features were `single-hart`,
`pre-init`, `no-xtvec`, `no-xie-xip` and `custom-setup-interrupts`.
An early D121 entry shim at `0x30043100` disabled interrupts before entering
upstream `_start` at `0x3004310c`. Custom hooks retained ROM DMA shutdown,
E907 setup and BOOT recovery. Upstream startup handled data and BSS setup.

Symbols resolved, but the linker rejected the SRAM budget. `__image_end` was
`0x30046e64`; `__bss_end` was `0x30047098`, 152 bytes beyond the reserved stack
boundary. The map is `/tmp/weird-hal-riscv-rt-probe.map` and the build log is
`/tmp/weird-hal-riscv-rt-probe.log`. This experiment preceded the final I2C reset
guard and touch call-timing adjustment, so it is not an exact final-tree size
comparison. It was not flashed or integrated. The compact D121 startup remains.

## Installed CLI

`cargo install --path tools/weirdo --locked --force` replaced
`/build/user/.cargo/bin/weirdo` with the final sources. Running that executable
from a new temporary directory with
`--board guition-jc4827q343 build flash-agent` succeeded using its cached,
embedded SDK. This build did not use a project manifest in the working directory.
The log is `/tmp/weird-hal-review-installed-build.log`.

## Hardware validation still needed

The standard QSPI `SpiDevice` full-duplex path and peripheral release/retry paths
have host tests and cross-build coverage but have not been exercised on this
board. The existing qualified NOR command path remains available. The rebuilt
interactive image also needs a physical regression test before being described
as hardware validated.
