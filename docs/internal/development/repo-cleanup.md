# Repository cleanup, 2026-10-27

## Documentation boundaries

Public READMEs and `docs/*.md` describe current use, API contracts and limits.
`CONTRIBUTING.md` owns repository layout and check commands. Development design,
implementation notes, reviews, historical captures and Python diagnostics live
under `docs/internal/development/`. Historical records retain their original
command lines and workstation paths; Markdown links follow the new locations.

The Q343 README no longer claims multitouch and NOR identity are unverified.
The GT911 README documents `initialize`, and the simulator README names the
current interactive demo. Current guides no longer describe old backup options,
a single-contact default, or RESET as necessarily restoring factory firmware.

## Removed or simplified

- Eight `scripts/build-d121*.sh` wrappers, each of which only invoked a named
  `weirdo build` preset. `scripts/check.sh` invokes the CLI directly in a loop.
- Duplicate CLI and board-generator formatting passes; `cargo fmt --all`
  already includes both packages in the main workspace.
- The CLI's legacy output-copy block that wrote preset ELFs and AIC files into
  `examples/d121/target` in addition to the environment output directory.
  Build output now stays under `target/weirdo/<environment>/`.
- The redundant `q343-fast-boot` environment alias. Use `q343-flash` instead.
  The internal panel diagnostic has its own development configuration.
- Obsolete build-cache directories for the CLI and board generator from when
  they had separate workspaces were moved to a temporary directory outside the
  repository. Their obsolete ignore entries were removed.
- Weirdo now lives in `crates/weirdo`, alongside the other workspace packages.
  The D121 application configuration lives in `examples/d121/weird.toml`.
  Named Q343 builds run from that application directory; the repository root
  no longer selects a board. The CLI's embedded SDK includes the firmware
  configuration and collects the CLI once through the `crates` directory.

## Retained deliberately

The archived Python files remain together because factory readers and serial
assertions depend on their transport and image helpers. They are not in the SDK
or CI and are not the supported upload workflow. Their original tests accompany
them for reference.

The read-only flash inspector firmware remains separate from the writable flash
agent. Its restricted opcode set is useful during reverse engineering, and its
CLI preset still has a real build and consumer. PSRAM, internal scanout, touch,
ROM recovery and UART diagnostics likewise retain distinct diagnostic roles.

The audit found no unimplemented Rust stubs to remove. The test-only dead-code
allowance in `display_config` covers fields used by target-only register code.
Public APIs and compatibility aliases were not removed merely because an
example does not call them. Vendor downloads and factory backups were preserved.

## Validation

`sh scripts/check.sh` passed after removing the wrappers and legacy output
copies. It covered host tests, Clippy, both chip selections, generated custom
boards, every firmware preset, rustdoc and the graphics simulator. The local
transcript is `/tmp/weird-hal-cleanup-check.log`.

All local Markdown file links resolved across 45 documents. The 16 archived
Python unit tests passed from their new directory, and the four remaining
shell scripts passed syntax checks. Dependency manifests and lockfiles were
unchanged. No hardware was accessed or flashed.

After relocating the CLI and application configuration, the full check passed
again; its transcript is `/tmp/weird-hal-layout-check.log`. Explicit board
selection works at the root, unconfigured root commands request a board, and
`q343-flash` resolves from the firmware directory with its 396 MHz setting.
Local documentation links also passed after the moves.

## Internal firmware separation, 2026-10-27

Application examples now contain only the console and multitouch applications.
Hardware diagnostics, including the animated panel's CRC/cancellation acceptance
tests, live in `docs/internal/development/firmware/d121`. This package has
`publish = false`, an explicit local manifest/configuration, and is excluded from
the installed SDK. The factory inspector retains its Q343-only board check in
its build script, so direct Cargo builds enforce it too.

Required flash/recovery payloads live in `crates/weirdo/firmware/d121`. They also
have `publish = false`, but their sources remain bundled in Weirdo because its
flash and recovery commands compile them. Neither diagnostics nor payloads are
listed by `weirdo build --list`. No public diagnostic preset remains as a hidden
alias. Development commands select an explicit local Cargo manifest instead.
Custom manifests now retain their own release optimization level; bundled
application presets still select their tested size settings.

The full `scripts/check.sh` run passed, covering both chip matrices, custom
boards, all relocated diagnostics, both recovery payloads, Clippy and simulator
tests. The separate 396 MHz panel environment built successfully. The dependency
audit passed across all seven lockfiles. Logs are
`/tmp/weird-hal-internal-firmware-check.log`,
`/tmp/weird-hal-internal-firmware-396.log`, and
`/tmp/weird-hal-internal-firmware-dependencies.log`.

No serial connection or flash write occurred during this reorganization. The
requested hardware update still requires the owner's manual BOOT/RESET entry.
