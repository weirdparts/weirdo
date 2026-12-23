# Project libraries and reproducible dependencies

Status: Rust commands implemented, 2026-10-28; foreign host adapters implemented,
2026-10-31, with host resolution and build checks passing. This extends the
[runtime integration plan](foreign-runtimes.md). `add`, `remove`, `lock`, `sync`
and `tree` delegate to Cargo; see [the CLI guide](../../reference/weirdo/cli.md#libraries-and-tools).
Foreign-runtime declarations, locking, sync and build consumption are implemented.
MicroPython filesystem deployment is implemented as `weirdo deploy`; `sync`
remains host-only. See [deployment validation](validation/micropython-package-deploy-2026-10-31.md)
for the transaction contract, source hardware acceptance and bytecode limitations.
See [Rust command validation](validation/project-libraries-2026-10-28.md).
See [foreign library validation](validation/foreign-libraries-2026-10-31.md)
for the implemented host adapters. IDE integration remains separate work.

## One workflow, native package systems

Adopt uv's separation of declarations, locking and synchronization, and
PlatformIO's environment-specific library selection. Reuse each ecosystem's
package implementation where possible. Weirdo should not maintain a new registry,
Rust resolver or sketch dependency finder.

The useful reference behaviors are:

- [uv dependency commands](https://docs.astral.sh/uv/concepts/projects/dependencies/)
  edit the project manifest, while its
  [lock/sync workflow](https://docs.astral.sh/uv/concepts/projects/sync/) preserves
  existing locked versions unless an update is needed or requested.
- [PlatformIO libraries](https://docs.platformio.org/en/latest/librarymanager/dependencies.html)
  are declared in project configuration and isolated between environments.
- [Arduino sketch profiles](https://docs.arduino.cc/arduino-cli/sketch-project-file/)
  describe pinned platforms and library dependencies, including local libraries.
- [MicroPython packages](https://docs.micropython.org/en/latest/reference/packages.html)
  use micropython-lib and `mip` package metadata rather than the PyPI index.

## Authoritative manifests

Rust dependencies stay in `Cargo.toml`, with `Cargo.lock` as the authoritative
resolution. `weird.toml` selects the Cargo package, board, executor, boot layout
and application features. Do not add a second Rust dependency list to it or
generate a replacement Cargo.toml behind the user's back. Direct Cargo commands,
rust-analyzer and workspace inheritance must continue to work.

For example, this already works in the generated Rust application's Cargo.toml:

```toml
[dependencies]
# Alongside the generated weird-hal dependency:
embedded-graphics = "0.8"
```

`weirdo build` builds that dependency graph through Cargo today. Users can use
`cargo add embedded-graphics@0.8` now. Cargo also already supports Git/path
dependencies, optional features and disabling default features. See
[cargo add](https://doc.rust-lang.org/cargo/commands/cargo-add.html).

Arduino and MicroPython library declarations use schema 1. These illustrative
versions are examples rather than recommendations:

```toml
schema = 1
default_env = "panel"

[env.panel]
board = "boards/panel.toml"
framework = "arduino"

[env.panel.libraries]
ArduinoJson = { version = "7.0.4" }
panel-widgets = { path = "lib/panel-widgets" }

[env.sensor]
board = "boards/sensor.toml"
framework = "micropython"

[env.sensor.libraries]
calibration = { path = "lib/calibration" }
```

The selected framework determines the default registry. Identifiers retain the
native ecosystem's naming rules; an Arduino library name is not a PlatformIO
owner/name slug, and a MicroPython package name need not equal its import name.
Support explicit source records for Git URLs with commits and remote package
metadata. Resolve relative paths from the declaring project, not the shell's
current directory. Reject ambiguous sources and unsupported version syntax.

Library maps inherit by key with existing environment composition. `remove`
can exclude an inherited library. Keep per-environment graph resolution isolated
for the foreign runtimes. Rust environments selecting the same Cargo package
share its manifest and workspace lockfile; environment features remain additive
Cargo features. Use separate Cargo packages if genuinely different dependency
graphs are needed. Separate output directories do not change Cargo semantics.

When importing a native Arduino project, offer an explicit migration from
`sketch.yaml`, or keep it authoritative in native-project mode. Never repeatedly
merge two editable dependency lists. In Weirdo-managed mode, generate the Arduino
profile from the declaration and lock; treat it as derived build input. Native
Arduino CLI/IDE use must consume that same prepared profile and libraries.

The current Weirdo-managed build uses a generated local platform plus isolated
CLI data, sketchbook and build-cache directories. It installs the exact archives
from the lock with dependency installation disabled, then lets Arduino CLI
perform sketch preprocessing and library discovery. This works with the source
built Rust-backed core without publishing a Boards Manager platform. Exporting
an IDE-consumable native profile and importing existing sketch.yaml files remain
separate work; they are not implied by current package support.

## Commands

```sh
weirdo add embedded-graphics@0.8
weirdo remove embedded-graphics
weirdo sync
weirdo lock
weirdo lock --upgrade
weirdo tree
```

`add` and `remove` edit the authoritative manifest and refresh the lock. Runtime
selection comes from the selected environment. Rust delegates to Cargo's native
manifest editing and resolution, preserving comments, workspace declarations,
features and target/dev/build dependencies. The common interface should expose
the supported source and feature options without reimplementing their resolver.

`sync` fetches or prepares the locked dependencies locally. It does not upgrade
versions, open a serial port, install globally or mutate a device. `lock` creates
or refreshes resolution after manual edits; `--upgrade` deliberately updates
versions, with an option to target a package. For Rust, use Cargo's lock and
update operations and preserve Cargo's workspace scope. `tree` reports the
effective graph and why a dependency is present.

`--env` selects which environment's manifest is managed. Resolve project metadata
for these commands without requiring a connected board or complete hardware
wiring. Never edit a bundled example or the installed SDK cache when there is no
application manifest; direct the user to `weirdo init` instead. Require explicit
package selection for ambiguous Cargo workspaces rather than editing an arbitrary
member. Display the affected manifest when several environments share it.

Add `--locked` and `--offline` semantics consistently. Locked operations fail if
declarations and resolution disagree. Offline operations use only cached sources
and fail clearly when something is missing. Current Rust builds already require
an existing Cargo.lock to remain valid; preserve that default until a deliberate
CLI policy change. Adding a dependency must update the lock so the next build
works without a separate manual repair.

Builds and runs use the effective locked graph and fetch missing cached sources
as needed. They must not upgrade just because a newer release exists. A command
failure must not report synchronization success; preserve useful backend errors
and make any manifest/lock changes visible.

## Locks, caches and native adapters

Keep Cargo.lock intact rather than copying its package graph into a second lock.
For the foreign runtimes, introduce a committed `weird.lock` recording each
environment's complete direct/transitive graph, immutable revisions and content
hashes. Include package-source identity, framework/core version, relevant tool
versions and the declaration digest. Define the lock schema with those adapters;
do not add an empty lock format before it has a consumer.

Rust uses Cargo's own cache. Arduino uses its CLI for registry/library resolution
and compilation; generate exact profiles, including dependencies, and use isolated
library storage. Do not let globally installed libraries silently satisfy an
undeclared dependency. Verify the profile behavior and remote-source handling
against the pinned Arduino CLI before claiming reproducible resolution.

For MicroPython, consume upstream package metadata and file layouts in a small
host adapter. This needs additional host locking logic because installing a
package with `mip` alone does not create our project lock. Traverse dependencies,
detect cycles and conflicting file ownership, pin moving Git references and
hash the exact files. Do not introduce a general PyPI resolver or require the
board to have networking. Share cached content between projects but materialize
each environment separately.

Prefer `.py` source initially. When using `.mpy`, record the compiler/VM format
and relevant target features. Check the installed VM before deploying bytecode;
matching a Python language version is insufficient. Follow
[MicroPython's compatibility rules](https://docs.micropython.org/en/latest/reference/mpyfiles.html).
Native MicroPython modules and frozen modules require a firmware build; ordinary
Python library files can be deployed without rebuilding the interpreter.

Local path libraries remain editable and are not falsely described as immutable
locked artifacts. Record their relative location and report dirty or changed
content in reproducibility output. For a release, archive their exact source
alongside the application. Package authentication stays in native credential
stores; do not embed credentials in a committed manifest or lock.

## MicroPython device deployment

Keep local dependency synchronization separate from device writes. Implemented
`weirdo deploy` consumes the selected environment's locked libraries and writes
an already-compatible MicroPython filesystem over the standard raw REPL protocol.
This command is MicroPython-specific and fails for other runtimes. It does not
flash the interpreter, format storage or erase unrelated application files.

Maintain a device-side inventory of Weirdo-owned files. Compare hashes, detect
collisions with user files, and only remove obsolete files owned by that inventory.
Stage writes where supported; interrupted deployment must be detected and
recoverable. Do not claim filesystem-wide atomicity from individual file renames.
`deploy --recover` repairs an interrupted transaction; `--no-restart` leaves
the friendly REPL open. The ordinary command requests a soft reset after a
verified commit. Script execution through a future `run main.py` command could
point to deployment for missing packages instead of rewriting storage silently.

Support native tools such as mpremote without making host Python mandatory for
the normal Weirdo deployment path. uv may manage optional host build/test tooling,
but neither uv nor pip is the package installer for the MicroPython device.

## Acceptance and delivery

The Rust adapter is implemented before the C ABI milestone. Implement Arduino
and MicroPython library adapters alongside their runtimes,
before calling those integrations first-party complete.

Required checks include:

- Add/remove a real Rust dependency, build the generated firmware, relocate it,
  and build through Cargo as well as Weirdo. Preserve the no-executor boundary.
- Handle workspaces, local paths, Git revisions, optional features and renamed
  crates through the native package manager without clobbering unrelated fields.
- Preserve a valid lock on ordinary sync/build; reject stale locked input,
  missing offline sources, hash mismatches and unsupported runtime selections.
- Check inherited foreign library maps and environment isolation. Lock all
  transitive requirements and prove that unrelated global installs cannot alter
  the build. Keep generated native metadata reproducible from the same inputs.
- Test MicroPython `.mpy` mismatches, interrupted file transfers, library removal
  and collisions with user files. No host-only package command may touch hardware.

A package being resolvable is not proof that it works on this HAL. Rust libraries
must support the target and selected features; Arduino libraries may require
unimplemented peripherals or vendor-specific APIs; MicroPython packages may need
modules absent from a given VM build. Report these constraints without claiming
that every package in an ecosystem is supported on every board.
