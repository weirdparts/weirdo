# Board and Rust runtime initialization, 2026-10-28

Implemented the first milestone of the
[runtime integration plan](../foreign-runtimes.md). `weirdo init` selects a
catalog or custom board, then Rust with Embassy or Rust without an executor.
Both templates use `no_std`. Arduino and MicroPython requests fail explicitly;
no foreign-runtime port or C ABI is claimed by this change.

Board loading, `board list` and the wizard share the SDK catalog. Named boards
and inherited local definitions become editable project-local snapshots. The
original `--chip` shorthand keeps its Embassy default. New fully specified
commands work without a terminal; missing selections fail without creating a
project. Schema 1, executor fields and image fingerprints are unchanged.

Generation stages the complete project and SDK in a sibling temporary directory
before publishing. Linux/macOS use `rustix` for a no-replace rename; Windows uses
the standard rename behavior. The dependency version was already locked through
`tempfile`. Tests cover export failure, existing directories, a destination
created during export and dangling destination symlinks. No ordinary Unix rename
fallback can replace an existing empty directory.

## Validation

- `sh scripts/check.sh` passed. This includes 30 CLI tests, configuration tests,
  Clippy, chip cross-builds, diagnostics, dependency boundaries and simulator
  comparisons. Local transcript: `/tmp/weird-hal-runtime-init-check.log`.
- Generated Q343 projects for both runtimes passed formatting, linking, image
  packaging and Clippy after moving to paths containing spaces. The no-executor
  project also built for a custom BBV/UART2 configuration. Its normal dependency
  graph contained no Embassy crates. Existing custom Embassy BAV/BBV checks passed.
- `sh scripts/check-dependencies.sh` passed across all seven workspaces. Local
  transcript: `/tmp/weird-hal-runtime-init-dependencies.log`.
- A real macOS PTY exercised `init PATH`, catalog selection and the no-executor
  option. It produced a Q343 project with `executor = "none"`. Unit tests also
  cover custom/copy selection, invalid input, EOF and explicit cancellation.
- `cargo install --path crates/weirdo --locked` updated the local CLI. The
  installed executable created and resolved a new Q343/no-executor project
  without a terminal. Local transcript: `/tmp/weird-hal-runtime-init-install.log`.

These are host and cross-build results. The generated templates were not uploaded
to a board in this validation. No serial port, flash or recovery media was used.
Linux and Windows execution still rely on CI or future platform validation.
