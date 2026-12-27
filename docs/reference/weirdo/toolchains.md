# Managed toolchains

Weirdo installs the tools your project needs. You do not install Rust, LLVM,
newlib, Git, Make or Python yourself, or set compiler path variables. Each project pins an exact toolchain release, so the same
project builds with the same compilers on every machine.

Managed tools run on macOS 13 or later and on glibc Linux, on ARM64 and x86-64.
The installer does not support Windows or musl hosts yet. The first download
needs network access and some disk space. Serial and USB access may need OS
device permissions, separate from the build tools.

## Pin a release

Keep the release selected by `weirdo init`. A Logica project uses
the CH32X035 tools. Diretta uses the fabric compiler for circuits and USB-C for uploads.
The AG32 toolchain includes OpenOCD for SWD recovery.
This excerpt is for a custom D121 project.

```toml
schema = 1
default_env = "prototype"

[toolchain]
version = "2026.10.31"

[env.prototype]
board = "boards/custom.toml"
# Other application settings...
```

`weirdo init` writes this pin and adds `/.weirdo/` to `.gitignore`. Commit
`weird.toml`, your sources, board definitions and the dependency lockfile. The
lockfile is `Cargo.lock` for Rust, or `weird.lock` for Arduino and MicroPython
libraries.
Do not commit `.weirdo/` or build output.

A project without a `[toolchain]` table uses the D121 release `2026.10.31`. Add an
explicit pin before you share a project.

## Install and update tools

```sh
weirdo sync           # Install tools and resolve/fetch project dependencies
weirdo sync --locked  # Require dependency locks to stay unchanged
weirdo sync --offline # Use only installed tools and cached downloads
weirdo build
```

`build`, `run` and the commands that compile a flash agent install missing
tools automatically. Commands that only list devices or open the terminal do
not install a toolchain. `sync` never connects to hardware.

## Releases

| Release | Contents | Used by |
| --- | --- | --- |
| `2026.10.31` | Rust, Zig, newlib, Make, Python, MicroPython, Arduino CLI and ctags | D121 |
| `2026.11.02` | Includes the QingKe Rust target and WCH USB ISP helper | CH32X035 |
| `2026.12.10-r2` | Includes the fabric toolchain and AG32 OpenOCD | Older Diretta projects |
| `2026.12.25` | A newer fabric toolchain, with corrected signed carry chains | Diretta and custom AG32 boards |

Each release pins the exact Rust compiler and standard libraries, LLVM
inspection tools, the Zig C/C++ compiler, newlib headers and the applicable
upstream runtime sources. MicroPython projects also get a standalone Python to
run upstream MicroPython's build generators, and GNU Make bootstrapped with the
managed compiler. Upload and the terminal are written in Rust.

Weirdo builds Arduino ctags from its pinned source with the
managed compiler, including on ARM Macs without Rosetta. The build copy renames
an internal macro that conflicts with Darwin headers. It uses the upstream
release timestamp instead of build-time date macros. The original source and
license stay in the store.

Weirdo checks every downloaded archive against a SHA-256 digest bundled in
weirdo before it extracts or runs it. Weirdo rejects an unknown release and
never substitutes a newer compiler. It changes no global Rust defaults or shell
profiles. Cargo stays responsible for Rust dependency resolution and
`Cargo.lock`. Arduino and MicroPython libraries use
[per-environment declarations and locks](../arduino/libraries.md).

Third-party licenses remain in the installed source archives and tool
distributions.

## Where tools live

Weirdo installs tools once per user, in `~/.weirdo/` or in the absolute path
set by `WEIRDO_HOME`. Every project that pins the same release shares them.

| Path | Contents |
| --- | --- |
| `store/` | Each verified package once, keyed by its SHA-256. Files are read-only. Releases that pin the same compiler share the same files |
| `toolchains/RELEASE/HOST/` | One release, as hard links into the store, so it takes no extra space. On macOS, Rust is an APFS clone instead |
| `downloads/` | Verified compressed archives, kept until `cache prune` |
| `cargo-home/`, `zig-cache/` | Cargo's source cache and Zig's compilation cache, shared by all projects |

A project's own `.weirdo/` holds only its prepared library sources. Library
downloads and the extracted SDK stay in the OS user cache directory. Weirdo
also supplies Mozilla's root certificates for Cargo on hosts without a system
certificate package. TLS verification stays on.

## Free space

```sh
weirdo cache prune
```

`sync` and `build` register each project in the store. `cache prune` keeps the
releases pinned by registered projects that still exist. It removes other
releases, unreferenced packages, downloaded tool archives and the SDK caches of
other weirdo versions. The next `sync` or
`build` reinstalls a pruned release, from the network if needed.

`cache prune` does not touch Cargo's and Zig's caches. Delete them only when no build is
running.

Deleting a project's `.weirdo/` removes its prepared libraries. The next `sync`
recreates them. Keep the store if you need to work offline.

## Reproducible builds

The toolchain pin selects compilers and upstream runtime sources. It does not
pin the weird-hal SDK. Arduino and MicroPython projects use the SDK bundled
with the installed weirdo binary. Keep the weirdo binary or source revision
with the project if you need reproducible builds. Generated Rust projects
vendor their SDK in `vendor/weird-hal` instead.

With the same inputs, images do not depend on the project path or on
`WEIRDO_HOME`. Firmware built from Rust presets or from Arduino and MicroPython
projects can still differ between two installations of the same weirdo binary.
Weirdo extracts the bundled SDK under each user's cache directory, and Cargo
hashes that location into crate identities. This does not affect generated Rust
projects. Reproducibility across host platforms is untested.

## Safety and sharing

Weirdo never installs a download that stopped before checksum verification. It
serializes installations of a release and publishes complete packages
atomically. Project paths and `WEIRDO_HOME` may contain spaces. Moving a project does not affect its tools.

> [!CAUTION]
> Share a store only between users who trust each other. Any process that can
> write to it can change the tools other projects run.

Building weirdo itself from source is a contributor workflow. It still needs the
Rust toolchain from the repository's `rust-toolchain.toml`.
