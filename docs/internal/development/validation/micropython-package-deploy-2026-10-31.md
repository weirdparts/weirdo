# MicroPython package deployment — 2026-10-31

## Implementation

`weirdo deploy` consumes the selected environment's locked native mip graph and
local sources, then uses upstream MicroPython raw REPL/raw-paste framing over the
existing Rust serial transport. It does not invoke host Python, install a
compiler, build firmware, enter a ROM loader, or program firmware partitions.
`sync` remains a host-only operation. Port selection retains the existing
multiple-device refusal and explicit `--port` behavior.

Packages live under `/lib`. Device metadata records the environment, package
source/version records and SHA-256 file hashes. This is one package set per
device, not independent per-environment installations. Updates preserve
unmanaged files and refuse modified managed files; removal applies only to the
previous managed set. Missing managed files can be reinstalled. Application
sources are not deployed by this command.

The transaction stages and reads back every new file and old-file backup before
publishing a journal. It replaces files individually and writes the package
manifest last. A committed marker makes cleanup restartable. Recovery validates
all backup hashes and paths before restoring files; it refuses unexpected files
and corrupt metadata. A disconnected operation does not continue writes over a
possibly desynchronized serial session. `deploy --recover` reconnects and repairs
it; ordinary deployment recovers before installing another set.

This is not a filesystem-wide atomic package update. A reset during replacement
may expose an incomplete set to boot.py/main.py before the host reconnects.
Recover before running Python after interruption. Initial marker creation can
also be interrupted; an unrecognized reserved directory is preserved for manual
inspection instead of guessing that its files are disposable. Tests simulate
failure between filesystem operations, not arbitrary flash-sector tears.

New firmware puts `/lib` before `.frozen` and enables upstream persistent
bytecode loading. Old firmware can use a managed `boot.py` import-path bootstrap;
existing user startup files are refused. Portable `.mpy` files are checked against
the running VM version and a conservative maximum 31-bit small-integer contract.
Native/architecture-specific bytecode is refused. Registry resolution continues
to select source packages; explicit URLs and local packages can supply bytecode.
Firmware freezing requires source files.

The installed minimal firmware lacks optional bytes.decode and string-formatting
facilities. Transfer snippets use basic bytes/string operations and bounded file
chunks; no device json, binascii or hashlib dependency is required. File size is
queried using seek/tell, avoiding timestamp conversion in os.stat on this port.

## Software evidence

- Weirdo host tests: 61 binary tests plus 4 library tests passed; two hardware
  tests remain ignored by default. Coverage includes locked dependencies,
  raw-paste flow control and errors, install/update/removal, unchanged-file
  no-op, user-file protection, import conflicts, path validation, bytecode
  rejection, and missing-file reinstall.
- Fault injection interrupts every mutation during update and rollback. Recovery
  produces the old or fully committed new file set, never a mixed recovered set.
  Corrupt backups and unknown transaction contents are preserved and refused.
- `cargo clippy -p weirdo --locked --all-targets -- -D warnings` passed.
- `scripts/check-micropython-devices.sh` passed actual upstream native VM/VFS/GC
  checks and imported a portable `.mpy` produced by the pinned mpy-cross.
- `scripts/check-foreign-runtimes.sh` passed target compilation, linking and image
  checks for Arduino and MicroPython SRAM/PSRAM probes with updated runtime sources.
- `scripts/check-foreign-projects.sh` passed Q343 and synthetic D121BBV builds
  across Rust, Embassy, Arduino and MicroPython, RAM/NOR images, relocated
  projects, dependency locks and identity refusal. The library fixture also
  removes the toolchain directory temporarily and confirms deployment reaches
  port selection without reinstalling a compiler or changing the lock.

## Physical evidence

Board: Guition JC4827Q343, D121BAV, `/dev/cu.usbserial-110`, 115200 baud.
Installed firmware: MicroPython 1.29.0, source import supported, bytecode loading
not yet enabled. No firmware was flashed during this work.

- [Hardware package test](q343-package-deploy-hardware-2026-10-31.log): install
  and import version 1, update to version 2, verify after raw soft reset, remove,
  and compare `/weird-validation.txt` and `/finalizer.txt` byte-for-byte.
- [CLI deployment](q343-package-deploy-cli-2026-10-31.log): resolve the internal
  local Probe package and deploy offline through the public command.
- [Friendly startup](q343-package-deploy-friendly-2026-10-31.log): the CLI-installed
  module imports with VALUE=42 after application startup; `/lib` precedes frozen
  defaults. An initial checker attempt consumed a stale friendly prompt; the
  corrected checker waits for a distinct result marker before asserting success.
- [CLI removal](q343-package-deploy-remove-2026-10-31.log): deploy the fixture's
  empty environment and remove the probe without touching application firmware.
- [Final console/storage acceptance](q343-post-package-deploy-repl-2026-10-31.log):
  Ctrl-C, input, GC, raw REPL, repeated soft reset, display/touch acquisition and
  saved-file verification passed; a demo restart was requested.
- The final release executable was installed at `~/.cargo/bin/weirdo`, compared
  byte-for-byte with the build output, and used for an offline no-op deployment.
  It [verified zero changed files](q343-package-deploy-installed-2026-10-31.log)
  and requested the application soft reset. CLI SHA-256:
  `8dec0b45502cf00bfbd7a71f27df69f2fdb1036928f1aa17aef14f3378480014`.

Final filesystem additions are the empty package manifest and managed `/boot.py`
compatibility bootstrap. The test module and transaction directory were removed.
Actual new-firmware `.mpy` execution and physical power cuts during deployment
remain unqualified; native execution, target builds, host fault injection and
hardware source deployment are distinct evidence.

Follow-up: [portable `.mpy` qualification](micropython-mpy-2026-10-31.md)
subsequently verified the corrected firmware on hardware, including bytecode
install/update, invalid-header refusal and imports after power cycling.
Physical power cuts during an active deployment remain unqualified.

## Runtime impact

| Board/part and boot mode | Rust | Embassy | Arduino | MicroPython | Weirdo/templates | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| Q343/D121BAV, installed persistent firmware | Not affected | Not affected | Not affected | Hardware-passed source package deployment and console/storage regression | Native deploy tested; no template change | Existing BOOT recovery firmware unchanged |
| Q343/D121BAV, new SRAM/persistent builds | Not affected | Not affected | Build regression | `/lib` precedence and bytecode loading build-checked; bytecode hardware execution pending | Bundled runtime sources updated | First-stage recovery unchanged |
| Synthetic D121BBV custom board | Not affected | Not affected | Build-only regression | Build-only regression; no second physical board | Relocated project/custom-board checks | Existing generated recovery requirements retained |

Fixture and reproduction commands:
[deployment acceptance](../runtime-probes/micropython-deploy/README.md).
