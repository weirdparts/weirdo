# Arduino libraries

Arduino projects declare their libraries per environment in `weird.toml`.
Weirdo records the resolved versions and content hashes in `weird.lock`.
Commit both files. Weirdo prepares library sources in `.weirdo/`, which you do
not commit. All projects share the build tools. See
[managed toolchains](../weirdo/toolchains.md).

Arduino libraries need toolchain `2026.10.31` or later in `[toolchain]`.

## Declare libraries

```toml
[env.app.libraries]
"Adafruit GFX Library" = { version = "1.13.0" }
"My Sensors" = { path = "lib/MySensors" }
```

Library names and exact versions come from the Arduino Library Manager index.
Omit `version` to take the latest release the first time you lock or when you
upgrade explicitly. The lock then keeps that choice during ordinary syncs and
builds.

A local library's `library.properties` name must match its declaration.
Arduino CLI's resolver handles its `depends` constraints and registry
dependencies alike. Add remote `.zip` URLs and `github:OWNER/REPO` archives
with `--url`. For a GitHub reference, use `NAME@REF` with `add`, or `version`
in the source record. Weirdo pins the resulting archive to a commit and
hash.

## Manage them from the CLI

```sh
weirdo add "Adafruit GFX Library@1.13.0"
weirdo add "My Sensors" --path lib/MySensors
weirdo lock
weirdo sync
weirdo tree
weirdo tree --invert "Adafruit GFX Library"
weirdo lock --upgrade
weirdo remove "My Sensors"
weirdo sync --locked --offline
weirdo build
```

| Command | Effect |
| --- | --- |
| `add`, `remove` | Edit the selected environment's declarations and refresh its lock |
| `lock` | Resolve manual edits while keeping existing versions |
| `lock --upgrade [NAME]` | Resolve again for all packages, or for the named ones |
| `sync` | Install the pinned tools and prepare the environment's libraries under `.weirdo/libraries/NAME/` |
| `tree` | Show the locked graph. `--invert NAME` shows why a package is present |

`--env NAME` selects another environment. `--offline` requires cached tools and
sources. `--locked` rejects a missing or stale lock. An environment with no
libraries builds without a lock. Library commands do not need a connected
board or finished wiring, and they never write to a device.

`build` uses the locked graph. It downloads any sources missing from the cache
and checks them against their locked SHA-256 digests. A source that changed at
its URL fails verification instead of changing the build. Run
`weirdo lock` after editing declarations by hand.

## Inheritance and local paths

Library tables inherit by name, and a child's declaration replaces that
library's whole source record. To drop an inherited library, run
`weirdo --env CHILD remove NAME`, or use TOML's quoted dotted-key syntax:

```toml
[env.test]
extends = "app"
remove = ['libraries."Adafruit GFX Library"']
```

Local paths in `weird.toml` are relative to the project root. The
command-line `--path` is relative to your current directory. Local files stay
editable, and weirdo copies them fresh for each build and checks their
dependency metadata against the lock. A path entry is not an immutable
archive, so commit those sources with the application if you need
reproducible builds.

## How sketches are built

Weirdo runs the pinned Arduino CLI with isolated directories, the exact locked
archives and the Rust-backed core. Arduino CLI handles sketch prototypes,
include discovery and compilation. Globally installed libraries and Arduino
environment variables never supply dependencies. Local `.ino` sketches get
normal prototype generation, and C++ projects can keep `main.cpp` with
`setup()` and `loop()`.

## Compatibility

A package that resolves may still need hardware APIs that do not exist here.
A library works when it uses only the APIs in [the Arduino core](../arduino.md)
and selects its bus pins explicitly. On Diretta stick to libraries using
digital pins, timing or Serial. The following bus and filesystem coverage
applies to D121. `Wire` and `String` are implemented.
File/FS provides the documented LittleFS subset with an explicit owner. SD/FAT,
vendor filesystem extensions and vendor-specific HAL APIs are not supported.
On D121, USB is not supported either.

The repository's compatibility fixture builds Adafruit GFX 1.13.0 and CRC32
2.0.0 against the display and touch adapters. Both have run on D121BAV. See the
[compatibility record](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/validation/arduino-compatibility-2026-10-31.md).
