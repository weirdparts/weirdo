# Rust project library commands

Implemented and checked on macOS, 2026-10-28. No device was connected through
these commands and no firmware was flashed.

## Scope

`weirdo add`, `remove`, `lock`, `sync` and `tree` delegate to native Cargo.
`cargo_metadata` selects the application workspace/member without resolving
sources or validating hardware. Rust dependencies remain in Cargo.toml and
Cargo.lock. Arduino, MicroPython, weird.lock and device filesystem deployment
remain planned in [project libraries](../project-libraries.md).

`lock` uses `cargo update --workspace`, preserving existing dependency versions
where possible. `lock --upgrade` uses Cargo's explicit update operation, with
optional package specs and `--precise`. `sync` uses locked fetch for the firmware
target. `tree` uses locked Cargo tree with the same chip/environment feature
selection and disabled default features as an application build.

References for the native behavior:

- [Cargo update](https://doc.rust-lang.org/cargo/commands/cargo-update.html)
- [Cargo metadata](https://doc.rust-lang.org/cargo/commands/cargo-metadata.html)

## Evidence

- Eight library tests exercise real Cargo subprocesses. They cover local paths
  from nested working directories, relocation, renamed/optional dependencies,
  features, comments, target/dev/build sections, virtual workspaces, inherited
  workspace declarations, pinned Git revisions and deliberate Git updates.
- Missing/stale locks are rejected by sync/tree. Offline missing-source errors
  propagate. Locked edits fail without changing the manifest or lock in the
  tested toolchain. Commands select environments before hardware validation and
  refuse to fall back to editing SDK examples.
- `cargo test --locked -p weirdo`: 38 tests passed.
- `sh scripts/check.sh`: passed, including formatting, Clippy, cross-builds,
  board configuration tests, diagnostics, recovery payloads, rustdoc and graphics
  simulator checks. Generated firmware adds embedded-graphics, references its
  types, survives relocation, and builds through both Weirdo and Cargo. Removing
  the dependency updates the lock and the firmware builds again. The no-executor
  template remains free of Embassy dependencies. The BBV tree selects BBV instead
  of the default BAV feature.
- `sh scripts/check-dependencies.sh`: advisories, bans, licenses and sources passed
  across all seven workspaces. Existing allowed duplicate-version warnings remain.
- `cargo install --path crates/weirdo --locked`: installed successfully. The
  installed binary created a fresh Q343 Rust application and completed offline
  add, sync, tree, remove and locked lock commands.
- Local documentation links and `git diff --check` passed.

Host logs for this run are `/tmp/weirdo-libraries-tests.log`,
`/tmp/weird-hal-libraries-check.log`,
`/tmp/weird-hal-libraries-dependencies.log` and
`/tmp/weird-hal-libraries-install.log`. They are temporary local evidence, not
repository artifacts. The installed-binary smoke project is
`/tmp/weirdo-libraries-installed.jKKGyC/app`.

## Findings during implementation

Canonicalize local dependency paths before passing them to Cargo alongside the
canonical manifest path. Mixing macOS `/var` and `/private/var` spellings produced
unnecessarily long relative paths that would not survive relocation.

Cargo's forward feature tree does not show every feature activated at the root.
Use `tree --edges features --invert weird-hal` to verify the selected chip's
activation. The first cross-build test asserted against the forward rendering;
the corrected inverse-tree assertion passes for BBV.

Cargo owns workspace edits, including pruning an unused workspace dependency
when its last use is removed. Weirdo does not rewrite those declarations itself.
It reports files changed before a failed Cargo operation and does not attempt
an automatic rollback over possible concurrent user edits.
