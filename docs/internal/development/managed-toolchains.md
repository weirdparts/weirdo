# Maintaining managed toolchains

Weirdo's user workflow must require only the installed CLI. Project creation pins
`[toolchain].version` and ignores `/.weirdo/`. Sync owns installation; build, run,
flash-agent builds and Cargo library commands use the same shared tools.
Discovery and terminal operations must not trigger tool installation.

## Release contract

Treat a published `crates/weirdo/src/toolchain/<version>.toml` as immutable.
A compiler, target header, runtime source or wrapper behavior change requires a
new tested release before publication. Reject unknown pins. Update init
templates and supported examples together. Projects without a toolchain table
use the D121 release. The [release table](../../reference/weirdo/toolchains.md#releases)
lists the supported pins.

Use official upstream distributions with pinned SHA-256 digests. Download with
Rust, verify before extracting or executing, and publish complete packages
atomically. Do not rewrite stable compiler wrappers or headers while a
concurrent build may be reading them. Keep verified archives in the store
root's `downloads/`; prune deletes them because every kept package is extracted.

Installed tools live in `WEIRDO_HOME` (default `~/.weirdo`; avoid a default
containing spaces). `store/<key>` entries are immutable and read-only: the key is
an archive digest, or `installed-<digest>` for rust-installer output. Release
views under `toolchains/<release>/<host>` hard-link store entries so tool paths
stay ordinary paths and binaries find their siblings without resolving symlinks.
On macOS the Rust prefix is copied instead, as APFS clones. rustc finds `std` from
its own path, and macOS may report the path of another hard link to the same file.
Never write through a view's linked file. Replace it with a new file
(`store::replace`) and make build copies with `copy_writable`. A release's Rust
prefix merges every component it pins, including additional targets. Never
install into an existing view. Each view lists its store keys in `.weirdo-store`
for `cache prune`. Installs hold the store lock shared and the release's
`.install.lock` exclusively; prune holds the store lock exclusively. Cargo's
registry and Zig's cache are shared under the store root. Remap the shared
Cargo home to `/weird-toolchain/cargo-home`. so firmware digests do not depend
on the build host.
The embedded SDK must exclude `.weirdo/`, targets and generated Python caches.
Do not change global Rust defaults, shell profiles or the user's package manager.

Retain third-party notices. GNU Make is bootstrapped from its retained source
using the managed compiler. Newlib's source archive supplies headers and notices;
the two generated configuration headers are retained under `runtimes/libc`.
The macOS iconv/charset interfaces come from cargo-zigbuild with its MIT license.
Mozilla certificates come from pinned webpki packages, with CDLA-Permissive-2.0
notices, so Cargo does not require a system CA package. Never disable TLS checks.

Release `2026.10.31` adds Arduino CLI 1.5.1 and its embedded, pinned built-in
tool index. Its official ctags archive is x86-only on macOS, so build ctags from
commit `abc8fca7499f44c725122881cd380a88c37abe0e` on every host using managed
GNU Make and Zig. In the build copy, rename its reserved `__unused__` macro,
which conflicts with Darwin headers, and replace build date/time macros with
the release timestamp. Preserve non-UTF-8 bytes in the original C sources.
The original archive, source and license remain available.

Keep Arduino's data, sketchbook and build-cache directories explicit and ignore
ambient `ARDUINO_*` overrides. Materialize only declared/locked libraries in each
build. Provision all built-in tools before invoking CLI commands, since Arduino
otherwise downloads missing helpers during initialization. Local zip installation
uses `--no-deps` after Weirdo verifies its locked checksum. Dependency constraints
are solved by Arduino CLI against a generated aggregate root, because `lib deps`
accepts exactly one argument despite its plural usage help. Do not replace its
resolver or sketch discovery with a handwritten scanner.

## Compiler integration

Rust components are installed from official archives into a private prefix,
without rustup. Zig supplies host C/C++ compilation, libc headers and linking.
Its bundled Clang frontend compiles D121 C/C++ with the explicit RV32IMAC/ILP32
ABI and medany code model. Rust's LLVM tools inspect final ELF files and provide
LLD. Keep native host compilation separate from target compilation.

MicroPython uses a temporary copy of its pinned source. Its qstr generator is
adjusted to preprocess one input per command because Zig's multi-input host
preprocessor fallback omits implicit include paths. Upstream's parallel workers
remain enabled. The expected source line must match exactly; source upgrades
must reconsider this adjustment. Host mpy-cross disables an unnecessary map and
strip step; use managed LLVM size instead of a system binutils program.

QSTR definition preprocessing also uses a typed `-x c` input file. Zig's stdin
fallback otherwise loses target header lookup. Each preprocessing step has its
own Make recipe so a failed compiler cannot be hidden by a successful trailing
sed command. Keep the exact pinned-recipe guard and the managed project builds.

Use temporary aliases for upstream scripts/Make that split paths on whitespace.
Test projects containing spaces and movement after tools have been installed.
Rust-installer's prefix parser also needs such an alias. Do not turn these
upstream limitations into manual environment-variable requirements for users.

## Acceptance

Run `scripts/check.sh`, `scripts/check-foreign-projects.sh` and
`scripts/check-dependencies.sh`. Run the built CLI with NEWLIB_INCLUDE,
FFI_LLVM_BIN, runtime source overrides, developer compiler paths and Rust homes
unset. Check both foreign examples, their first-stage loaders, required recovery
refusals, and Rust with/without Embassy. Keep experiments RAM-only.

`scripts/check-managed-install.sh` runs in a minimal Ubuntu container with the
CLI at `/opt/weirdo` and examples at `/examples`. It first checks that Cargo,
Rust, C compilers, Make, Python and Git are absent. It exercises init, tool
installation, Cargo fetching, all three framework builds and offline sync.
Use the container's native filesystem for writable projects: some host-sharing
filesystems do not implement the atomic no-replace rename required by init.
CI includes this check alongside relocated foreign projects.

A build pass is not hardware acceptance of a new target compiler. Keep final
ELF identity, undefined-symbol and PSRAM atomic-instruction audits enabled.
Record new firmware digests and qualify execution on hardware before promoting
an experimental runtime. Preserve all early BOOT recovery requirements in
[runtime support](runtime-support.md).

## Open issue: SDK location changes firmware

Rust preset and Arduino/MicroPython firmware can differ between two users
running the same Weirdo binary. Presets and foreign runtimes build from the
bundled SDK, extracted under each user's cache directory. Their manifests
(`examples/d121`, `runtimes/d121`, `crates/weirdo/firmware/d121`) are standalone
workspaces, so the SDK crates are path dependencies outside the workspace root.
Cargo hashes the absolute path of such dependencies into crate identities. The
hashes appear in symbol names (`.Lanon.<hash>.N`) and change the image layout.
`--remap-path-prefix` cannot fix this. Confirmed on 2026-11-08: the same preset
built from two copies of one SDK gave different `.aic` files. Rebuilding from
the same location gave identical ones. Generated Rust projects are not affected,
because `vendor/weird-hal` is inside their workspace.

Fix options, deferred until the SDK publishing plan is decided:

1. Use the SDK as versioned crates from a registry, or from a vendored directory
   replacing that registry. Registry identities do not depend on disk location.
   This is the idiomatic fix.
2. Build presets and runtimes from a vendored project laid out like the one
   `weirdo init` generates, so every SDK path stays inside the workspace.

Avoid rewriting firmware manifests into a generated workspace at build time:
profiles, patches and the lockfile would all need to be carried over.
`scripts/check-reproducibility.sh` uses one SDK location for both builds, so it
does not catch this. When fixing it, extend the check to build from a second SDK
location.
