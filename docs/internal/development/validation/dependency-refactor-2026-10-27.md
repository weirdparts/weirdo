# Dependency refactor validation, 2026-10-27

Implemented the dependency review recommendations in order:

1. Extracted `weird-chip-config` with no dependencies. It supplies D121 part
   capacities, channel counts and validated clock plans to host configuration
   and the hardware backend. Existing `chip::d121` and `chip::clock_config`
   paths remain reexports. Clock-plan fields remain private.
2. Gated firmware Embassy dependencies by application feature. Flash-agent and
   recovery graphs exclude Embassy and `static_cell`. The HAL `nor` feature now
   selects the backend NOR adapter as well as the portable library. Basic D121
   builds exclude `weird-nor` and `embedded-storage`.
3. Extracted `weird-gt911`, depending only on `embedded-hal`. It owns fixed-size
   report parsing and typed errors. Marker rendering remains in the demo.
4. Added graph boundary checks and pinned cargo-deny 0.20.2 checks for all seven
   workspaces in CI. Raised the `anyhow` minimum to 1.0.103.
5. Added MIT/Apache-2.0 licensing to all 13 local crates and license files at the
   repository root. Documented third-party notices, the serialport exception,
   single-hart critical sections, timer queue requirements and future foreign
   runtime adapter contracts.

## Verification

`sh scripts/check.sh` completed successfully. It includes both D121 variants,
custom-board generation and overflow rejection, all firmware binaries, host
unit tests, Clippy with warnings denied, rustdoc with warnings denied, the
Embassy host smoke test and framebuffer comparisons against the simulator.
The extracted GT911 crate has four tests covering five contacts, reorder,
partial/full release, bad reports and failures at each I2C phase. The simulator
compares alternating buffers after overlapping contacts and staggered releases.

The first run found a Clippy item-order issue in the extracted clock module.
Moving the public PLL decoder before its test module fixed it; the complete
suite then passed. Console Clippy now explicitly selects `console-demo`, so
making dependencies optional does not silently remove that binary from checks.

`sh scripts/check-dependencies.sh` passed advisories, bans, licenses and sources
for all seven workspaces with cargo-deny 0.20.2. The policy includes all optional
features and target platforms, build and dev dependencies, and unpublished
local crates. Duplicate-version warnings remain visible; no advisory is ignored.
The RustSec database commit was
`99670cfc0bc574433034b75876a4b791ccaa2efb`.

The local cargo-deny installation was upgraded from 0.18.3 to the CI version,
0.20.2, so the audit script can use its default checker path.

The initial policy rejected unversioned local path dependencies. The final
policy allows those for unpublished crates while rejecting registry wildcards.
License exceptions are limited to serialport 4.10.1 under MPL-2.0.

The updated `weirdo` was installed with `cargo install --path tools/weirdo --locked`.
The installed binary's `weirdo build console` succeeded and produced an 8,208-byte
AIC image using the new explicit console feature.

## Firmware size and hardware scope

The `q343-flash` interactive image is 15,888 bytes including the AIC container.
SHA-256:
`1affe67b9d11344de1bfa76c9064edc65dc51020de0c1de2604cf6240f34a10f`.

ELF symbols:

```text
__image_end    0x30046d0c
__bss_end      0x30046f88
__stack_bottom 0x30047000
__stack_top    0x30048000
```

The full 4 KiB stack reserve remains, with 120 bytes between BSS and the stack.
The linker and image packer reject overlap. This is a static layout check, not
measurement of the maximum runtime stack usage.

This refactor was not flashed to the physical board. The previous validated
multitouch firmware remains installed. Hardware behavior of the refactored
image still needs a separate upload and touch test. No Arduino or MicroPython
runtime port is claimed by this work.
