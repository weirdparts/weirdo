# Foreign library locking and native Arduino builds

Host implementation and checks passed on macOS ARM64, 2026-10-31. The installed
MicroPython storage image passed the owner's final normal-reset check before
hardware testing: the touch demo ran and responded. Subsequent Arduino hardware
acceptance is recorded below.

## Implementation

`[env.NAME.libraries]` is a schema-1 map. Rust continues to use Cargo.toml and
Cargo.lock. Foreign add/remove preserve TOML comments, resolve before publishing
manifest changes, and use `weird.lock` for each environment's complete graph.
Source records replace by library name during inheritance. Quoted dotted keys
allow removing names containing dots. Local sources stay editable; dependency
metadata changes invalidate the lock. Empty projects need no foreign lockfile.

The cache stores files by full SHA-256. Missing offline files, corrupt cached
bytes, stale locks, graph cycles, conflicting requirements and destination
collisions are errors. Sync and build use locked content. Package operations do
not open a serial device. No source is installed into a global Arduino sketchbook.

MicroPython consumes native mip package.json metadata and locks source files and
transitive dependencies. Moving shorthand references resolve through the provider
to immutable commits. Ordinary HTTPS files retain their URL plus content hash.
Sources are frozen using upstream MicroPython. Precompiled .mpy/native modules
remain explicitly unsupported. Local package.json supports file mappings inside
the package directory and native dependency records.

Arduino CLI 1.5.1 resolves constraints through a generated aggregate root. The
actual `lib deps` command accepts one root despite its plural help syntax. This
keeps conflict solving in the upstream implementation. Exact archive hashes and
versions are locked; zip installation uses `--no-deps`, and the installed names
and versions are checked against the graph. Local library.properties dependencies
participate in that same resolution.

The Arduino build now generates a local platform and invokes the native CLI for
sketch prototypes, include discovery and compilation. CLI data, user libraries
and build cache are isolated; ambient ARDUINO_* overrides are removed. The Weird
core still uses the Rust ABI. Final image identity, memory and unsupported-atomic
checks remain in Weirdo. F_CPU is emitted only for an explicit CPU clock plan.

Toolchain 2026.10.31 adds pinned Arduino CLI and built-in helpers. The published
macOS ctags archive failed with `bad CPU type in executable` on this ARM host.
The managed installer now builds the pinned upstream ctags source with Zig and
GNU Make. Its build copy renames the reserved annotation macro that collided with
Darwin headers and replaces date/time macros with the release timestamp. Source
files containing non-UTF-8 comments are preserved. Original source/notices remain
installed. The 2026.10.28 release and legacy unpinned-project fallback remain
available; new templates and public foreign examples explicitly select 2026.10.31.

## Validation

- `cargo test -p weirdo -p weird-board-config`: 52 CLI tests, four packaging/
  transport tests, and 15 board-config tests passed. Package tests cover native
  mip metadata, transitive locks, explicit updates, changed local metadata,
  inherited removal, live sources, collisions, cycles, conflicting versions,
  path traversal, bytecode refusal, corrupt caches and offline misses.
- `cargo clippy -p weirdo -p weird-board-config --all-targets -- -D warnings`
  passed; final formatting and whitespace checks passed.
- `scripts/check.sh` passed, including both chip variants, dependency boundaries,
  custom/relocated Rust projects, Embassy, diagnostics and the graphics simulator.
- `scripts/check-foreign-projects.sh` passed for Q343 and synthetic D121BBV/UART2,
  RAM/NOR images, all four init templates and identity/refusal checks.
- The integrated library fixture resolved a local Arduino Probe library with
  CRC32 >=2.0.0, locked CRC32 2.0.1, and built a sketch using generated prototypes.
  An incompatible direct CRC32 pin failed without modifying either manifest or
  lock. A fake global library could not satisfy an undeclared include. Offline
  sync and local metadata invalidation passed.
- Adafruit GFX 1.12.1 resolved BusIO 1.17.4 and synchronized offline. This is
  resolver/archive evidence, not a claim that GFX's peripheral requirements are
  implemented by this core.
- The final MicroPython fixture uses mip operator 0.2.0 plus a local module.
  The prepared modules imported and computed 42 in the actual native MicroPython
  VM, then built into a checked D121 PSRAM image. An earlier collections-defaultdict
  fixture proved resolution/freezing but requires ucollections, absent from the
  minimal port. The fixture and user guide now use operator instead.
- `scripts/check-dependencies.sh` passed across all workspaces. The internal
  loader Cargo.lock was refreshed for the added host-only URL/TOML/JSON packages.
  Advisory, source, license and ban checks passed; duplicate-version warnings remain.
- The installed `~/.cargo/bin/weirdo` was updated. Its final native Arduino
  archive preparation also verified the installed library names/versions against
  the lock.

The final Arduino multitouch RAM application is 37,680 bytes at
`examples/arduino/multitouch/target/weirdo/q343/application.wapp`, SHA-256
`44404514332afa2b2d5bc3a5ded5f7daf3c6c0d639eafb3d40979eab7c1be791`.
It was built using the installed CLI. The owner entered the ROM loader and the
native CLI verified the 14,864-byte SRAM first stage and 37,552-byte application
payload. The runtime reported `PSRAM RUNTIME OK` and `PSRAM ADOPT OK` in
`q343-native-arduino-ram-runtime-2026-10-31.log`. The owner confirmed responsive
multitouch, overlaps and clean releases. The upload transcript is
`q343-native-arduino-ram-upload-2026-10-31.log`; RAM hardware acceptance passed.
The serial capture exited successfully. This RAM test left the installed
MicroPython firmware and filesystem unchanged. Persistent testing followed below.

| Configuration | Rust / Embassy | Arduino | MicroPython | Weirdo / templates | Recovery |
| --- | --- | --- | --- | --- | --- |
| Q343 RAM | Broad checks passed | Native build, package fixture and physical multitouch test passed | Package freeze and native VM import passed | Managed tools, locks and relocated builds passed | Installed persistent image unchanged |
| Q343 NOR | Broad checks passed | Native build, RESET, cold boot and responsive multitouch passed | Verified image restored; startup, REPL, saved-file verification and responsive multitouch passed | Partition/identity refusal checks passed | Physical Arduino BOOT recovery passed, ROM stage 0 |
| Synthetic D121BBV/UART2 | Build-only | Build-only | Build-only | RAM/NOR and generated projects passed | Build refusal checks only |

## Persistent Arduino acceptance

The native-built persistent Arduino application is 41,344 bytes, SHA-256
`e8f22cfef223d8ddf9f9d2163df7fe3e7cddb157c53bd83ee7b5c597f9a83e5e`.
Its 13,840-byte NOR loader has SHA-256
`e619eaad079a8e882deafd82242d0082e1d3a59d555622d28e46819b7306c04a`.
The native CLI programmed and verified both, as recorded in
`q343-native-arduino-program-2026-10-31.log`. Writes were confined to the boot
region and application sectors at 0x40000; the filesystem at 0x240000 was not
programmed or erased.

After RESET without BOOT, the owner confirmed responsive multitouch and clean
releases. The bounded receive-only startup capture contained no bytes, so it
does not establish the UART startup sequence. Visual normal-boot acceptance
passed.

The cold-boot capture observed USB removal and reconnection, then recorded
`NOR VERIFIED; EXEC`, `PSRAM RUNTIME OK` and `PSRAM ADOPT OK` in
`q343-native-arduino-cold-2026-10-31.log`. The capture exited successfully. The
owner confirmed responsive multitouch and clean releases immediately after
reconnection. Cold-boot acceptance passed.

After BOOT/RESET, the read-only CLI query returned ArtInChip D12x ROM boot stage
0 in `q343-native-arduino-recovery-2026-10-31.log`. Persistent Arduino recovery
passed. Restoration of the verified MicroPython image follows without formatting
or programming its filesystem partition.

## MicroPython restoration

The saved MicroPython application was rehashed before restoration and matched
`5c47cde96398d778d9e1be59ef634a787f37a4ba5d4e2d7f20405552e7e798a8`.
The CLI restored it with the matching rebuilt NOR loader, SHA-256
`99eadbc6c9513fd5bf8bbf99e941e4b48cb3e990b95c2cdd0b37f4aa034b02ed`.
Programming and readback verification passed in
`q343-micropython-restored-program-2026-10-31.log`. The filesystem partition
was not formatted, erased or programmed by the flash operation.

After normal RESET, `q343-micropython-restored-repl-2026-10-31.log` recorded
`NOR VERIFIED; EXEC`, `PSRAM RUNTIME OK` and `PSRAM ADOPT OK`. The checker passed
interrupt/input, serial break, GC, raw REPL, repeated soft reset, explicit
display/touch ownership and exact contents of `/weird-validation.txt`. It then
requested a soft reset into the demo and exited successfully. The owner confirmed
responsive multitouch and clean releases. MicroPython remains installed, its
saved filesystem data is intact, and no serial checker remains attached.

## Remaining work

MicroPython filesystem package deployment over raw REPL is not implemented by
sync. IDE/native-profile export, sketch.yaml import, .mpy compatibility checks,
and the remaining Arduino core APIs are separate work. The foreign runtimes
remain experimental. No second physical board has been selected.

Keep `check-foreign-libraries.sh` in the relocated-project suite. CI builds the
native MicroPython VM before that suite so the package-import check executes.
Use the bring-up playbook for actual new-board qualification; these synthetic
builds are not physical qualification.
