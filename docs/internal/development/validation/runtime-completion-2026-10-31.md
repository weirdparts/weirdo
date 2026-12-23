# Runtime completion work

Historical implementation log. Later work supersedes the remaining-work list
below: [Arduino compatibility](arduino-compatibility-2026-10-31.md),
[package deployment](micropython-package-deploy-2026-10-31.md), and
[portable bytecode](micropython-mpy-2026-10-31.md). The current user-facing
matrix is [support status](../../../reference/support.md).

## Completed software increments

- Arduino and MicroPython `weirdo init` templates, interactive and explicit,
  with local board snapshots, pinned managed tools, RAM profiles, ignored build
  caches, and user-facing instructions. Both relocated generated projects built
  through `scripts/check-foreign-projects.sh`.
- Explicit MicroPython display/touch constructors and non-acquiring board ID
  enumeration. GC finalizers release abandoned claims. Duplicate acquisitions,
  stale generations, deinit/reopen, two independent devices, and reset revocation
  pass the upstream native VM test. Multitouch damage-render tests pass.
- Managed QSTR preprocessing uses typed input and separate Make recipe steps.
  A real managed MicroPython build passed without the former `stdint.h` failure.
- GPIO, UART and I2C bindings in MicroPython and C++ use the existing Rust HAL.
  ABI revision 4 adds general UART and bounded I2C transfers. Runtime console
  and enabled touch controllers remain reserved. I2C is an explicit FFI feature,
  included by the PSRAM runtime; small SRAM probes omit it.
- MicroPython enables bytearray, memoryview, slicing and nonblocking streams.
  Native VM tests cover partial UART progress, buffer reads, GPIO claims and
  I2C register reads. C/C++ ABI conformance and target image checks pass.

## Baseline physical check

Additional software increments now include upstream `bitbang-hal-ng` software
SPI, an Arduino core using upstream Print/Stream, and a partition-limited NOR
block adapter with upstream MicroPython LittleFS2. The native VM checks cover
filesystem format/write/rename/remount/read, erase-bit restrictions, boundary
refusals and GC. C++ ownership tests and target runtime builds pass. Storage
hardware acceptance and final relocated project checks are pending.

The previously built ABI-3 persistent MicroPython image was programmed and
verified on the Q343 through `/dev/cu.usbserial-110`. These are baseline artifacts,
not the new ABI-4 bindings above:

- Application: `6b70704438aa566565d1b9e073aff2c92e9921db208aa76d022e39e3301ea89e`.
- First stage: `58a7c38afc89daf6d616883ca9b912b4c47d294aa58dd3179fb812dff96d0c23`.

Warm-reset REPL acceptance passed in `q343-baseline-repl-retry-2026-10-31.log`.
The first checker expected the new enumeration API on the older image; its
compatibility branch was corrected before retrying. Ctrl-C, loops and sleeps,
serial break, input, GC, raw REPL, repeated soft resets and device reopen passed.

The owner confirmed touch after a cold boot. USB enumeration was temporarily
absent and the initial capture returned Broken pipe. After reconnecting, the
direct REPL acceptance passed in `q343-baseline-cold-repl-retry-2026-10-31.log`.
BOOT recovery reported stage 0 in `q343-baseline-recovery-retry-2026-10-31.log`;
a subsequent read-only query after the owner's ready response also reported
stage 0. These checks did not write flash. The new bindings still need their
own final-image hardware acceptance.

## ABI-4 storage RAM check

The 183000-byte MicroPython application with SHA-256
`635c4d57a27b42dbc6afa763dc758fa5f706e066e7751ea00c14d78716230728`
ran from PSRAM through the native Weirdo RAM loader. Startup and PSRAM adoption
passed. The log is `q343-storage-ram-startup-2026-10-31.log`.

The first console checker stopped because a filesystem warning appeared between
the soft-reset message and raw-REPL banner. The checker now accepts startup
messages between those markers; firmware now suppresses that warning in raw
mode. The latter change still needs a new-image hardware check.
`q343-storage-ram-repl-retry-2026-10-31.log` passed console, GC, device ownership,
serial break and repeated soft-reset checks on the already-running image.

Read-only storage reported 3520 blocks of 4096 bytes. Reads at both ends and
close/reopen passed. The first bytes were `eb 3c 90 4d 54 4f 4f 34 30 34 33`,
so the region is not erased. Startup did not mount or format it. The final
32 bytes read as `ff`. This does not establish that the intervening region is
unused. No flash write occurred during these read-only RAM checks. The checker left the board at
the friendly REPL with the interactive application stopped.

After the RAM check, block operations were adjusted to return negative errno
values on hardware failures, following upstream `vfs_blockdev.c`. They do not
raise or dispatch pending VM events inside a LittleFS operation. Invalid user
arguments still raise before starting a transfer. The native VM rerun passed,
including file import. This error-path change needs the final-image hardware
qualification alongside the raw-reset warning change.

Dependency audit, dependency-boundary checks, independent capability Clippy,
C/C++ conformance, target ABI links and both multitouch renderer models passed.

The owner then explicitly authorized formatting the configured filesystem
partition. `q343-storage-format-2026-10-31.log` records successful LittleFS2
format/mount, a 200-line file write/read, importing a stored module, and executing
stored `boot.py` followed by `main.py`. An intentionally unclosed file survived
soft reset, proving file finalizers flushed before the block owner was revoked.
Raw soft reset remounted storage without executing the startup files. The test
removed its boot/main/module files afterward, leaving `/weird-validation.txt`
and `/finalizer.txt` for persistence checks. It did not program firmware regions.

The final persistent application is built with SHA-256
`5c47cde96398d778d9e1be59ef634a787f37a4ba5d4e2d7f20405552e7e798a8`;
its NOR first stage is
`bf71f0e82be4123356e10b7af3a5efe74753151e9fb7532ad52688668e01968c`.
The owner completed BOOT/RESET. Installation and readback verification passed
in `q343-storage-persistent-program-2026-10-31.log`. The NOR agent identified
`85 20 18`, negotiated 460800 baud, programmed the application at `0x40000`
and first stage at zero, and preserved the filesystem and secondary ROM slot.
The initial persistent capture exited with Broken pipe before receiving boot
bytes; `q343-storage-persistent-repl-2026-10-31.log` is empty. A direct reconnect
passed the complete console, serial-break, GC, raw-REPL, device ownership and
repeated soft-reset checks in `q343-storage-persistent-repl-retry-2026-10-31.log`.
The 200-line validation file matched exactly after firmware replacement.
The intervening physical reset/power sequence was not explicitly confirmed,
so it is not counted as a qualified cold boot.

The receive-only power capture now retries transient control/read errors within
its existing deadline, closes failed serial handles, and reports capture gaps.
It still requires observed USB removal and never asserts a reset control line.
Clippy and its native build passed. The cold capture observed USB removal and
reconnection, recovered from two Broken pipe errors, and completed. Its raw log
`q343-storage-persistent-cold-2026-10-31.log` contains no startup bytes, so it
does not establish the exact startup sequence or timing.

The subsequent checker passed in
`q343-storage-persistent-cold-repl-2026-10-31.log`: interrupt handling, serial
break, input, GC, raw REPL, repeated soft resets, display/touch ownership and
the exact saved file contents. This establishes working firmware and retained
filesystem data after the requested unplug/reconnect test.

The owner completed BOOT/RESET on the installed image. The read-only query in
`q343-storage-persistent-recovery-2026-10-31.log` returned ArtInChip D12x ROM
boot stage 0. Final BOOT recovery passed without writing flash. A receive-only
monitor is listening for normal RESET in
`q343-storage-persistent-final-startup-2026-10-31.log`; visual multitouch
acceptance remains pending.

That monitor recorded ROM `A` beacons and then exited with Broken pipe. A direct
probe in `q343-storage-post-recovery-repl-2026-10-31.log` also received only ROM
beacons and timed out waiting for a Python prompt. This confirms the board was
still in download mode, not a failed MicroPython startup. No additional flash
write occurred. The checker is now waiting for normal RESET in
`q343-storage-final-reset-repl-2026-10-31.log`; its new `--resume-demo` option
requests a friendly soft reset after acceptance so visual testing can proceed
without leaving the demo interrupted at the REPL.

The next reset waiter also received only ROM beacons before Broken pipe;
`q343-storage-final-direct-repl-2026-10-31.log` confirmed ROM beacons after
reconnection. No post-recovery normal boot has yet been observed. The boot-wait
helper now closes disconnected handles and retries receive-only within one
bounded deadline. It clears partial parser state on reconnect and never replays
REPL commands or filesystem operations after a lost session. Its build and
Clippy passed. `q343-storage-reconnecting-reset-2026-10-31.log` then captured
`NOR VERIFIED; EXEC`, `PSRAM RUNTIME OK` and `PSRAM ADOPT OK` after normal RESET.
The full REPL/file checker passed and requested a demo restart. The owner
confirmed that the touch demo runs and responds. Normal startup, BOOT recovery,
console, stored data and visual touch acceptance now pass on the installed
MicroPython artifact. No serial tool remains attached.

Relocated project builds passed for Q343 Arduino/MicroPython in RAM and NOR
profiles, the synthetic D121BBV/UART2 profiles, and generated projects for all
four runtimes. The broad check exposed one stale refusal test for foreign init;
it now checks complete generated files and rejects unknown runtime names.
The corrected broad suite completed successfully, including the generated Rust/Embassy projects,
all existing firmware diagnostics, Clippy, documentation and graphics simulator.
The final source also passed the managed MicroPython persistent-image build and
the updated native block-error/import tests. The installed CLI remains the older
build; validation used the repository's freshly built Weirdo binaries.

| Configuration | Rust / Embassy | Arduino | MicroPython | Weirdo / templates | Recovery |
| --- | --- | --- | --- | --- | --- |
| Q343 baseline persistent ABI 3 | Not affected | Not affected | Hardware-passed baseline | Existing CLI flash verified | Hardware-passed BOOT entry |
| Q343 ABI 4 RAM | Shared HAL build checks | Host core and build checks | Hardware-passed console, storage read/write and soft-reset persistence | Managed image build/upload and relocated suite passed | Installed first stage unchanged |
| Q343 ABI 4 persistent | Shared HAL build checks | Native build, RESET, cold boot and responsive multitouch passed | Hardware-passed startup, console, file persistence and responsive touch | Managed image programmed and verified | Hardware-passed Arduino and MicroPython BOOT recovery, ROM stage 0, and normal RESET |
| Synthetic D121BBV/UART2 | Build-only; custom-board regression passed | Build-only | Build-only | Relocated suite passed | Build refusal checks only |

## Remaining sequence

Foreign host-library sync/locking and native Arduino builds now pass their
software checks; see [the package validation record](foreign-libraries-2026-10-31.md).
The native-built Arduino multitouch image passed physical RAM, persistent RESET
and cold-boot tests, with responsive tracking and clean releases confirmed by
the owner. Arduino BOOT recovery returned ROM stage 0. The verified MicroPython
image has been restored with flash readback verification. Normal RESET, REPL,
interrupts, raw mode, GC, repeated soft reset and retained-file verification
passed. The owner confirmed responsive multitouch and clean releases after
the checker restarted the demo. Its filesystem was not formatted. MicroPython
remains installed and no serial tool remains attached.
The MicroPython storage milestone and its regression checks are complete.
Arduino has a useful core subset but still lacks
Wire/SPI compatibility classes, String/heap support, analog I/O and IRQ adapters.
No second physical board has been selected. The synthetic D121BBV/UART2 fixture
remains a portability test, not a qualified product.
