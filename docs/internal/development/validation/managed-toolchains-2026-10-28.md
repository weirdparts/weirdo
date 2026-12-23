# Managed toolchains, 2026-10-28

Implemented project-local release `2026.10.28`: Rust 1.95.0, Zig 0.16.0,
newlib 4.6.0.20260123, GNU Make 4.4.1, CPython 3.12.16 and pinned MicroPython
v1.29.0 source/submodule commits. Each archive has an embedded SHA-256 digest.
Init pins the release and ignores `.weirdo/`. Sync installs applicable tools
and fetches Cargo dependencies; build/run use the same tools automatically.

## Software checks

- `scripts/check.sh`: passed, including Rust/Embassy builds, BAV/BBV,
  custom boards, relocated templates, library commands, recovery refusal,
  internal diagnostics and simulator agreement.
- `scripts/check-foreign-projects.sh`: passed for copied Arduino/MicroPython
  projects, both RAM stages, board identity, invalid port handling and foreign
  persistent-flash/library-command refusal.
- `cargo test -p weirdo -p weird-board-config`: passed.
- `cargo clippy -p weirdo --all-targets -- -D warnings`: passed.
- `scripts/check-dependencies.sh`: all ten workspaces passed advisories,
  bans, licenses and sources. Existing duplicate-version warnings remain.
- macOS ARM64: both foreign projects built from a path containing spaces with
  PATH=/usr/bin:/bin and NEWLIB_INCLUDE, FFI_LLVM_BIN, WEIRDO_SDK,
  WEIRD_RUNTIME_SOURCES, SDKROOT, RUSTC, CARGO_HOME and RUSTUP_HOME unset.
  Offline locked sync passed.
- Ubuntu 24.04 ARM64 minimal container: verified that external Cargo, rustc,
  clang, gcc, Make, Python and Git were absent. Managed installation,
  Rust/Embassy, Arduino, MicroPython and locked offline sync passed. No system
  certificate package or linker installation was needed. Native Linux writable
  storage was used because the host-sharing filesystem rejected init's existing
  atomic no-replace rename.
- x86-64 Linux is covered by the added CI job; it was not executed locally.
  macOS x86-64 artifacts are pinned but have not been executed locally.

The clean-container test found missing Cargo CA certificates and Make's linker
probe. Both now come from managed tools. The Mac check found Rust-installer's
space-sensitive argument parser, absent iconv linker interfaces, and Zig's
batched host preprocessing. These have explicit fixes and a maintained check.

## Runtime impact

| Board / boot | Rust | Embassy | Arduino | MicroPython | Weirdo/templates | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| Q343 D121BAV SRAM | Build passed | Build passed | Hardware-passed: managed-toolchain multitouch below | Hardware-passed: managed-toolchain multitouch below | Managed tools + init + sync passed | Existing recovery/refusal checks passed |
| D121BBV custom SRAM | Build passed | Build passed | Unsupported | Unsupported | Existing custom project checks passed | Existing checks unchanged |
| Q343 persistent | Build passed | Build passed | Unsupported | Unsupported | Existing image/flash gates retained | No recovery code changed; hardware not exercised |

No flash was written during this change. Foreign target C/C++ now uses the
Clang frontend bundled with Zig. Both multitouch hardware checks passed below. The ports
remain experimental. Earlier touch acceptance applies to its recorded binaries.

## Hardware retest preparation

Rebuilt both complete multitouch projects with the installed Weirdo and its
bundled SDK, using their pinned `2026.10.28` managed tools. Both builds passed
the image layout, identity, undefined-symbol and PSRAM instruction checks.

| Project | Envelope bytes | SHA-256 |
| --- | ---: | --- |
| `examples/arduino/multitouch` | 31,640 | `e8b4d776d151bca27beb6eb6f725f6d25791830677e190f7320c0aa357bb67b7` |
| `examples/micropython/multitouch` | 118,600 | `c4e06689396c532122d7040f59914234273d9847aca3ceb184a19f0f29ac3298` |

The Q343 USB serial bridge was enumerated at `/dev/cu.usbserial-110`.
Both uploads and visible display/touch acceptance passed, with a fresh manual
BOOT/RESET between them. These tests use RAM uploads, remove
recovery SD, and keep the existing persistent firmware intact. For each image,
record upload/readback and startup output, simultaneous finger tracking,
overlapping markers, partial release and complete release. A bridge listing
alone does not identify the chip or establish loader readiness.

### Arduino RAM handoff

After manual BOOT/RESET, the installed CLI verified all 14,864 SRAM loader
bytes, then verified and handed off 31,512 initialized PSRAM application bytes
from the Arduino envelope above. The serial capture reports `PSRAM ENTRY OK`,
`PSRAM RUNTIME OK` and `PSRAM ADOPT OK`. See the
[runtime capture](jc4827q343-managed-arduino-2026-10-28.log).
The 20-second receive-only terminal completed successfully. The owner confirmed
responsive, clean tracking after being asked to drag multiple fingers, overlap
them and release them one at a time. The exact simultaneous contact count was
not reported. This qualifies the recorded Arduino image's observed multitouch
behavior; persistent boot and recovery remain separate. No flash was written.

### MicroPython RAM handoff

After a fresh manual BOOT/RESET, the installed CLI verified all 14,864 SRAM
loader bytes, then verified and handed off 118,472 initialized PSRAM application
bytes from the MicroPython envelope above. The serial capture reports
`PSRAM ENTRY OK`, `PSRAM RUNTIME OK` and `PSRAM ADOPT OK`. See the
[runtime capture](jc4827q343-managed-micropython-2026-10-28.log).
The 20-second receive-only terminal completed successfully. The owner confirmed
responsive, clean multiple-finger tracking, overlaps and releases. The exact
simultaneous contact count was not reported. No flash was written. Persistent
boot, power-on behavior and recovery need their own qualification.
