# D121 watchdog clock correction

The [D12x user manual](https://aicdoc.artinchip.com/out/downloads/D12x_User_Manual.pdf),
version 1.7.4, section 11.2.1, page 463, specifies OSC24M divided by 750 as the
watchdog input. That is nominally 32000 Hz. The previous driver used the older
SDK's 32768 Hz constant, programming intervals approximately 2.4 percent too long.
The document hash and discovery are recorded in the
[RTC investigation](d121-rtc-2026-11-01.md).

The shared HAL now converts milliseconds to exactly 32 ticks per millisecond.
One validation/calculation helper rejects zero and values above 60000 ms before
register writes. Hardware reset uses the same clock definition for its one-ms
threshold. Host regression checks cover 1 ms, 1 second, 60 seconds and invalid
values including u32::MAX. No public API or ABI changed.

The internal Arduino RAM probe reads the documented watchdog count and threshold
registers while the public owner performs all writes. Six 500 ms measurements
compare the count against the existing monotonic timer, with a 0.5 percent ratio
tolerance. It checks the 60-second maximum threshold, then feeding and expiry at
2 seconds. Both counters share the source oscillator, so this does not establish
absolute frequency accuracy against an independent reference.

## Impact and qualification

| Board/part and boot | Rust | Embassy | Arduino | MicroPython | Weirdo/templates | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| Q343/D121BAV | Build checks passed | Same HAL; build checks passed | Counter/feed/expiry hardware-passed in RAM | Persistent reset, watchdog, REPL and saved files hardware-passed | Bundled SDK and generated project checks passed; configuration unchanged | Warm boot, BOOT recovery and cold start hardware-passed |
| Synthetic D121BBV | Build-only passed | Build-only passed | Build-only passed | Build-only passed | Custom profile checks passed | No physical board qualification |

Software and physical results are recorded below. The corrected persistent
firmware has been programmed and verified, including startup, reset and recovery
checks. Updating the host CLI alone does not update installed firmware.

## Build evidence

The targeted HAL boundary regression and full `scripts/check.sh` passed.
`scripts/check-ffi.sh` passed
generated-header agreement, C/C++ host conformance, RV32 links and image checks.
`scripts/check-foreign-projects.sh` passed Q343 and custom D121BBV projects,
all four runtimes, RAM/NOR stages and identity refusals.
The rebuilt CLI embeds SDK
`652173e76324327c8ef0b1229275713c256222d698bfdcf3fb565a84b172d7ab`.

The corrected public MicroPython multitouch NOR build produced WAPP SHA-256
`a79d0ca3aceba9f9e75fb02e84acdddefd05b575640905efde82d83521b90fd8`
and first-stage AIC SHA-256
`61d0fcaebcc4f39cedc50e4acfdc90fc6c40ee07ab4e9ea6c38ad5d3cfa4b12b`.
These artifacts were programmed, verified and qualified on the board as recorded
below.

The Arduino counter probe built and passed image checks. Its WAPP SHA-256 is
`1d6ae9e645ec101be0072134099a431fa8b4007d7693486a361088967878403f`.
The updated CLI was installed locally so subsequent public builds use the
corrected shared HAL.

## First RAM measurement

The [initial capture](q343-watchdog-clock-arduino-2026-11-01.log) verified the
1920000-tick maximum threshold, then measured 15881 ticks over 500065 us and
stopped at the ratio assertion. Watchdog expiry returned to the installed
MicroPython image, with NOR verification and PSRAM adoption reported.

The probe had waited after feeding but not after reconfiguration, which also
clears the running counter asynchronously. Manual section 11.2.5.2 requires one
watchdog clock before relying on the cleared count. A stale initial count from
the preceding maximum-threshold test could explain the short first sample.
The revised probe waits 100 us after reconfiguration and prints both raw
counter readings. The original tolerance is unchanged.
The revised WAPP SHA-256 is
`8b937fdc62e5eb9175d1284ced4b4ca8c43254c086648d79b7f270521ec92b7c`.

## Revised RAM measurement

The [retry capture](q343-watchdog-clock-arduino-retry-2026-11-01.log) passed.
All six samples counted 16001 ticks over 500065 or 500066 us, with starting
counts of zero or one. That is approximately 31998 ticks per nominal second,
consistent with 32000 Hz within sampling quantization and call overhead.
The settling delay resolved the first probe's discrepancy without changing its
tolerance or the HAL driver.

The 60000 ms threshold read back as 1920000. Feeding sustained operation beyond
the configured 2000 ms interval. After `WATCHDOG_CLOCK_PASS; EXPIRE_NEXT 2000ms`,
the capture shows NOR boot, application verification and PSRAM runtime/adoption.
The installed MicroPython firmware and filesystem were not written by this test.

A [second RAM run](q343-watchdog-clock-arduino-repeat-2026-11-01.log) also passed
all six samples, feeding and expiry. Counts were 16001 or 16002 over 500065 or
500066 us, followed by verified NOR boot and PSRAM adoption. The owner then
confirmed loader entry for installation of the corrected persistent image.

## Persistent installation

The [flash transcript](q343-watchdog-clock-micropython-flash-2026-11-01.log)
reports successful sector verification for the application and recovery loader.
Post-flash artifact hashes match the build evidence above. The flash operation
preserved the filesystem partition.

Both startup waits expired without receiving firmware output, before any owner
confirmation of RESET. A subsequent direct REPL attachment also received no
prompt. These attempts did not establish a boot failure or a successful boot.
No additional flash operations occurred.

After the owner confirmed RESET, the first attachment reached the REPL and
display checks but was interrupted by another physical RESET responding to an
older prompt. Its capture contains the resulting verified NOR startup. The
[uninterrupted repeat](q343-watchdog-clock-micropython-check-2026-11-01.log)
passed input, serial-break recovery, GC, raw REPL, repeated soft resets, device
ownership and the existing saved-file sentinel. It restarted the demo.

The [reset-services test](q343-watchdog-clock-reset-services-2026-11-01.log)
passed on the corrected persistent image. `machine.reset()` produced verified
NOR boot and watchdog reset flags. A 5000 ms watchdog remained active across VM
soft reset and subsequently reset the whole chip into verified NOR boot again.
Both saved-file sentinels were unchanged, and the test restarted the demo.
This establishes corrected-driver warm startup and runtime reset behavior.

The owner performed BOOT/RESET on the final installed image. The read-only
[recovery query](q343-watchdog-clock-recovery-2026-11-01.log) passed with D12x
ROM boot stage zero. No flash writes occurred.

The final [cold-start capture](q343-watchdog-clock-cold-2026-11-01.log) followed
observed USB removal and reconnection without BOOT or RESET. It captured NOR
application verification and PSRAM runtime/adoption. The owner confirmed that
multiple touch squares followed responsively and disappeared cleanly on release.
The [post-power-on REPL check](q343-watchdog-clock-cold-repl-2026-11-01.log)
passed input, serial-break recovery, GC, raw REPL, repeated soft reset, device
ownership and saved-file verification, then restarted the demo. All serial
tools exited and released the port.
