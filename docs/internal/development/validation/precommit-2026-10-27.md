# Initial implementation preparation, 2026-10-27

## Hardware

The installed Q343 interactive image booted successfully and its receive-only
capture showed advancing frame/heartbeat counts, successful status, contacts and
releases. The owner confirmed that the application worked. With SD removed,
holding BOOT across RESET subsequently returned to the D12x ROM loader:
`weirdo info` reported boot stage 0 and exited successfully. See the
[flash and recovery record](jc4827q343-reorganized-flash-2026-10-27.md).

The installed image SHA-256 is
`8e124e90be0a2bd5ee3284de0d005be62d5f6be8ef4fe39f77a86d4ac4d17be0`.

## Source cleanup and validation

Examples, internal firmware, documentation and the generated application template
now import the HAL directly. Board generation no longer publicly re-exports the
HAL. Board helpers still describe wiring and initialization.

`scripts/check.sh` passed after this cleanup, including both chip matrices,
all firmware packages, generated custom applications, Clippy, rustdoc and host
regression tests. Local log: `/tmp/weird-hal-precommit-check.log`.
The seven-lockfile dependency audit had already passed; this cleanup changed no
dependency selections.

The final installed-CLI build contains the updated direct-import sources and
produces the same 15,888-byte persistent image as the tested firmware:
`8e124e90be0a2bd5ee3284de0d005be62d5f6be8ef4fe39f77a86d4ac4d17be0`.
No additional flash was needed. The installed build log is
`/tmp/weird-hal-precommit-installed-build.log`.

## File review

The repository initially tracked only README.md. The initial implementation
includes source, manifests, seven lockfiles, CI, user documentation and internal
hardware records. Generated targets and vendor downloads are ignored. Candidate
files total about 1 MiB, with no individual file over 1 MiB or symlinks. A scan
found no obvious private-key or common access-token patterns. Raw historical
serial logs include NUL bytes; these are retained as hardware evidence, not
firmware build artifacts. This review is not a comprehensive security audit.

The reviewed set is staged as 228 files. `git diff --cached --check` passes and
all staged Markdown file links resolve. Git attributes preserve raw serial
captures without newline conversion or whitespace rewriting. No generated
build or vendor-download paths are staged. No commit was created during this
preparation.

## Internal SD recovery packaging

Removed the `recovery-files` public CLI command and its Rust command module.
The repository-only `docs/internal/development/tools/d121-recovery.sh` invokes
Weirdo's existing Rust build/packer using explicit internal environments. It
defaults to the tested flash agent; `--rom` selects experimental ROM entry.
The script is excluded from the installed SDK and does not access serial ports
or select or format disks.

`scripts/check.sh` passed again after this change. Integration checks built both
payloads, checked their boot configuration files, rejected an existing output
directory without altering its image, and confirmed Weirdo rejects the removed
public subcommand. Log: `/tmp/weird-hal-internal-recovery-check.log`.

## Unified flash command

Removed the separate `restore` subcommand. `flash --bin factory.bin` now selects
its existing full-device dump reader and programming path. The companion dump
manifest, chip, capacity, length and digest checks remain mandatory and run
before opening a serial port. Firmware input without `--bin` retains the
persistent-boot, board identity and primary-slot checks. No automatic backup
was introduced.

All 23 CLI tests and CLI Clippy passed after this change. Parser tests cover
both flash input modes and rejection of the old command; mock flash tests cover
incomplete/corrupt dumps and programming verification. Logs are
`/tmp/weird-hal-flash-bin-tests.log` and `/tmp/weird-hal-flash-bin-clippy.log`.
No hardware flash was performed for this command refactor.

## Backend-owned image packaging

Removed the standalone `pack` subcommand. D121 ELF/AIC conversion and validation
remain in the backend and run automatically during build, upload and firmware
flashing. No new public packaging command or backend-specific flag was added.

The full `scripts/check.sh` run passed after this change. Custom-board checks
now exercise wrong-chip rejection through `run` for both ELF and AIC inputs,
using a nonexistent port and requiring an identity error before port access.
Existing image parser and integrity tests remain intact, and CLI parsing rejects
the removed command. Log: `/tmp/weird-hal-internal-pack-check.log`.

## Remaining command review

The public CLI now has nine functional top-level commands: init, board, ports,
build, info, run, monitor, flash and dump. Removed the unimplemented debug
placeholder. Board listing, validation, resolved configuration and linker export
are grouped under `board`; example discovery is `build --list`; flash probing
is `info flash`. Existing command implementations and transport checks remain
in place. The old top-level spellings are rejected rather than hidden aliases.

The full check suite passed, including 24 CLI tests and custom-board checks for
listing without project selection, resolved environment overrides, exported
linker scripts and wrong-chip images. Nested info parsing preserves explicit
board/port selection and flash-agent baud options. The installed CLI was
updated and its help output checked. Log:
`/tmp/weird-hal-cli-simplify-check.log`.
