# MicroPython libraries

MicroPython projects declare their packages per environment in `weird.toml`.
Weirdo locks the resolved files and their hashes in `weird.lock`. Commit both.
`weirdo build` freezes the packages into firmware. On D121, `weirdo deploy` also installs
them on a running board without rebuilding. On Diretta, use `weirdo flash`
after changing packages. The firmware must fit in the USB application slots.

## Declare packages

```toml
schema = 1
default_env = "app"

[toolchain]
version = "2026.10.31"

[env.app]
framework = "micropython"
experimental = true
board = "boards/custom.toml"
executor = "none"
source_dir = "src"

[env.app.libraries]
operator = { version = "0.2.0" }
calibration = { path = "lib/calibration" }
```

Registry names refer to
[MicroPython's mip index](https://docs.micropython.org/en/latest/reference/packages.html),
not PyPI. Weirdo reads native `package.json` metadata, follows dependencies and
locks the downloaded Python source files. Cycles, conflicting versions and
duplicate destination paths are errors. Registry declarations take exact
versions. Omit `version` to take the latest release the first time you lock or
when you upgrade explicitly.

Add third-party sources with `--url`:

```sh
weirdo add sensor --url github:OWNER/REPO/path/package.json
weirdo add sensor@COMMIT --url github:OWNER/REPO/path/package.json
weirdo add sensor --url https://example.com/sensor.py
```

Weirdo resolves references in GitHub, GitLab and Codeberg shorthand sources to
commits. It pins HTTPS package metadata and individual `.py` URLs by content
hash. Relative file URLs resolve against the package metadata's location.

A local directory can hold Python files directly or a native `package.json`.
In that file, `urls` maps local files to module paths, and `deps` names
registry or remote packages. Local file mappings must stay inside the
directory.

## Manage them from the CLI

```sh
weirdo add operator@0.2.0
weirdo add calibration --path lib/calibration
weirdo lock
weirdo sync
weirdo tree
weirdo tree --invert operator
weirdo lock --upgrade
weirdo lock --upgrade operator
weirdo remove calibration
weirdo sync --locked --offline
weirdo build
```

`add` and `remove` edit the selected environment and refresh its lock. `lock`
resolves manual edits while keeping existing versions. `lock --upgrade`
resolves again for all packages or the named ones. `sync` installs the pinned
tools and prepares the libraries under `.weirdo/libraries/NAME/`. `--offline`
requires cached tools and sources. `--locked` rejects a missing or stale lock.
An environment without libraries builds without a lock. None of these commands
need a board or finished wiring, and none write to a device.

`build` uses the locked graph. It downloads any sources missing from the
cache and checks them against their locked SHA-256 digests. A source replaced
at its URL fails verification instead of changing the build. Use `--env NAME` to select
another environment.

### Inheritance and local paths

Library tables inherit by name, and a child's declaration replaces that
library's whole source record. To drop an inherited library, run
`weirdo --env CHILD remove NAME`, or use TOML's quoted dotted-key syntax:

```toml
[env.test]
extends = "app"
remove = ['libraries."operator"']
```

Local paths in `weird.toml` are relative to the project root. The
command-line `--path` is relative to your current directory. Local files stay
editable, and weirdo copies them fresh for each build and checks their
metadata against the lock. Commit them with the application if you need
reproducible builds.

## Freeze into firmware

`build` uses upstream MicroPython's compiler to freeze `.py` libraries into the
firmware alongside `source_dir`. A library cannot overwrite an application
source file. Freezing needs `.py` sources.

## Deploy to a running board

```sh
weirdo add calibration --path lib/calibration
weirdo --port /dev/cu.usbserial-110 deploy
# Edit the local library, then deploy again. No build or flash is needed.
weirdo --port /dev/cu.usbserial-110 deploy --offline
weirdo remove calibration
weirdo --port /dev/cu.usbserial-110 deploy
```

Close other serial monitors and leave the board running MicroPython. `deploy`
interrupts the application and resets the VM in raw REPL mode. It installs the
environment's locked packages in `/lib` and reads them back to verify them.
Then it requests a friendly soft reset to start the application again.
`deploy` does not install a compiler, change firmware partitions or format
storage. The filesystem must already be mounted and writable.

| Flag | Effect |
| --- | --- |
| `--offline` | Use only cached packages and local sources |
| `--no-restart` | Stay at the REPL afterwards. Connect with `weirdo monitor` |
| `--recover` | Repair an interrupted deployment without installing anything |

`--env NAME` selects the dependencies, and `--port` chooses among connected
boards. `deploy` always needs a current lock, so run `weirdo lock` after you
edit declarations by hand. `deploy` picks up local source edits without
relocking, but changed package metadata needs a new lock.

`deploy` uploads only declared libraries and their dependencies. It does not
upload `source_dir`, `main.py` or firmware configuration. Use
[`weirdo fs`](../weirdo/cli.md#fs) for application and data files, including
`/main.py`.

### Ownership

`/.weirdo-packages.json` records the selected environment, the resolved
packages and file hashes. Each device has one managed package set, and
deploying a different environment replaces it. `deploy` deletes a file that
leaves the dependency graph only if it still matches its last deployed
contents. It refuses unmanaged files, user edits and conflicting `.py` and
`.mpy` modules. Move conflicting files aside or restore their original
contents before you retry. There is no force mode.

New firmware imports `/lib` before frozen modules. On earlier firmware,
`deploy` can create a small managed `/boot.py` that adds that path. It refuses
to overwrite an existing user `boot.py`. The managed `/boot.py` stays when you
remove packages. Filesystem packages can override frozen defaults. Remove the
override and the frozen version loads again. Removing a frozen module itself
needs a firmware rebuild.

### Recovery

`deploy` stages and verifies uploads before they replace active files.
Staging needs room for the new files, backups of changed files, and metadata.
If a connection or power failure interrupts a deployment, run:

```sh
weirdo --port /dev/cu.usbserial-110 deploy --recover
```

Recovery reads the journal in `/.weirdo-deploy`. If the commit was
incomplete, it restores the previous set. If the commit completed, it finishes
cleanup. An ordinary `deploy` also recovers first. Do not edit these reserved
files. Replacement is atomic per file, not across the whole set. After a power
loss, recover before you run the application. Recovery refuses corrupt backups
and files that changed since the interruption.

### Bytecode

Local packages and explicit URLs can contain portable `.mpy` bytecode. Before
it writes anything, `deploy` checks the running VM's bytecode version and
small-integer width. It refuses native and architecture-specific code,
including output of the native and Viper emitters. The D121 firmware supports
portable format-6 bytecode with up to 31-bit small integers. Compile with a
matching `mpy-cross` and `-msmall-int-bits=31`. If the firmware cannot load
`.mpy`, update it once or use `.py` sources.

Each file can be up to 4 MiB, and a set can hold up to 4096 package files.

> [!CAUTION]
> Package deployment is experimental. Keep backups of files you cannot replace.

## Compatibility

Some packages need built-in modules this port does not have. The tested set
is micropython-lib's `defaultdict` and `operator`. Both build and run in the
native VM.

## Status

Portable format-6 `.mpy` installation, updates, refusal of incompatible
headers, file preservation and cold-start imports passed on D121BAV.
Deployment passed repeated update and reconnect tests. Recovery passed after a
power loss between completed file operations. Power loss during a flash
program or erase pulse is untested. One historical cleanup timeout is still
unexplained. See the
[package deployment record](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/validation/micropython-package-deploy-2026-10-31.md)
and the [`.mpy` record](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/validation/micropython-mpy-2026-10-31.md).
