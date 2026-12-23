# Runtime expansion and reliability

This record separates software coverage from physical qualification for the six
runtime/CLI improvements. It does not supersede earlier hardware evidence.

## Deployment investigation

The historical `q343-mpy-cleanup-2026-10-31.log` only identifies a response read
timeout after VM identity; it lacks the operation/phase information needed to
attribute it to a particular cleanup command. The immediate soft-reset reconnect
bug was reproduced and fixed separately in the earlier parity record.

The new opt-in `hardware_deployment_soak` preserves the existing managed module
set and saved-file sentinels. Each round installs a dedicated probe, updates it,
removes it, collects cyclic/fragmented allocations, imports the changed module,
reconnects immediately after a friendly reset, and checks saved files. Failures
leave the transaction journal intact instead of blindly retrying a mutation.
`WEIRDO_SOAK_ROUNDS` selects 1–1000 rounds, default 30. Set `WEIRDO_TEST_PORT` and
`WEIRDO_TRACE_DEPLOY=1`; run this test alone on the physical serial port.

The first attempt timed out in an intentionally heavy 64-batch GC command,
before any probe/package write. A second run uses four batches per deployment.
`hardware_gc_timing` gives deliberately long commands a 120-second response
budget to measure that workload separately. Ordinary deployment commands retain
the 15-second budget. Raw-paste errors now identify negotiation, window read,
credit offset or end acknowledgement, in addition to output/error EOF phases.
The historical cleanup cause remains unresolved until supported by a trace.

## Shared implementation

ABI revision 7 adds a synchronous RGB565 buffer copy, watchdog ownership/feed,
hardware reset and raw reset flags. Headers and both foreign adapters change
together. Native Rust retains its existing embedded-graphics framebuffer API.
The display copy validates stride/length, clips in wide coordinates, and does
not retain foreign memory. MicroPython uses the unmodified upstream framebuf
module. Its 64 KiB GC heap favors tiles over full-screen Python buffers.

Virtual `machine.Timer(-1)` uses upstream `shared/runtime/softtimer.c` for the
queue and wrapping deadlines. The adapter validates periods and rejects hard
callbacks, roots active owners, coalesces missed periods, retains pending work
when the scheduler is full, and cancels stale registrations. It dispatches only
in VM foreground, after Rust calls return. A separate registration per init
prevents queued callbacks from invoking a replacement handler. Rust/Embassy keep
their native time APIs; Arduino keeps its standard millis/delay APIs.

`weirdo fs` reuses the existing raw REPL/filesystem transport. General application
files do not enter the package manifest. Explicit overwrite flags, verified
staging, same-directory rename and reserved/managed-path refusal preserve the
boundary between package deployment and user files.

`weirdo monitor --elf` uses maintained addr2line/gimli/object libraries. It
annotates labelled instruction addresses and preserves raw logs. It does not
claim stack unwinding or matching a running binary merely because addresses
fall within an ELF. Cargo runner integration uses the existing RAM loader and
keeps persistent writes explicit. New Rust templates and foreign builds retain
source line information outside the uploaded image.

## Watchdog and RTC register review

Primary references are ArtInChip Luban-Lite commit
`77fbe30dd2de366fae702ece84e1694153d94591`:

- [D12x peripheral addresses](https://github.com/artinchip/luban-lite/blob/77fbe30dd2de366fae702ece84e1694153d94591/bsp/artinchip/sys/d12x/include/aic_soc.h)
- [D12x clock definitions](https://github.com/artinchip/luban-lite/blob/77fbe30dd2de366fae702ece84e1694153d94591/bsp/artinchip/sys/d12x/include/aic_clk_id.h)
- [D12x selects watchdog v1.0](https://github.com/artinchip/luban-lite/blob/77fbe30dd2de366fae702ece84e1694153d94591/bsp/artinchip/sys/d12x/Kconfig.chip)
- [Watchdog register implementation](https://github.com/artinchip/luban-lite/blob/77fbe30dd2de366fae702ece84e1694153d94591/bsp/artinchip/hal/wdt/hal_wdt.c)
- [CMU v1.2 clock gates](https://github.com/artinchip/luban-lite/blob/77fbe30dd2de366fae702ece84e1694153d94591/bsp/artinchip/hal/cmu/aic_hal_clk_def_v12.c)

D12x defines WDT at `0x19000000`, WRI at `0x1900f000`, and WDT clock control at
CMU+`0x020c`. The v1.0 watchdog has banked clear/interrupt/reset thresholds and
protected command pairs. The driver owns the register block through Peripherals;
it disables watchdog IRQs, selects bank zero, permits feeding throughout the
interval and requests reset on expiry. Read-back verifies running configuration.
Clock calculations use the SDK's nominal 32768 Hz definition. The vendor timeout
helper instead approximates seconds as 32000 ticks, so precision is not claimed.
No write-lock mode that requires reset to unlock is enabled.

The SDK's D12x address/clock map does not define a verified calendar RTC block.
The generic SDK RTC driver targets other hardware variants. A reset flag named
RTC_POR does not establish calendar functionality. RTC remains unsupported for
D121BAV until a matching register/board contract is available. The first vendor
PDF download timed out. The follow-up below records the subsequently downloaded
and examined manuals.

Hardware qualification of watchdog feed/expiry, intentional reset, warm/cold
startup and BOOT recovery is recorded below for the tested images. The watchdog
keeps running after owner drop or VM reset; GC must not silently disable it.

## Compatibility projects

Development-only projects live under `runtime-probes/arduino-libraries` and
`runtime-probes/micropython-libraries`. Their lockfiles identify actual upstream
packages. The Arduino build exposed missing public Print/Stream/WString headers;
forwarding headers reuse ArduinoCore-API rather than duplicating those classes.
The embedded SDK watcher now detects new files in native runtime directories.

The host suite exercises framebuf raster operations, GC ownership, clipped copies,
invalid lengths, timer teardown and scheduler pressure, watchdog stale handles,
and explicit file overwrite/interruption behavior. A real RV32 ELF fixture
checks DWARF source/function lookup, split serial lines and unmatched addresses.
Target builds alone do not qualify physical touch, display or watchdog behavior.

## Impact and remaining acceptance

| Board/part and boot | Rust | Embassy | Arduino | MicroPython | Weirdo/templates | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| Q343/D121BAV RAM | Build checks; shared watchdog tested through foreign bindings | Build checks; same owned watchdog, native time unchanged | GFX/CRC32, responsive touch, watchdog and deliberate trap hardware-passed | framebuf/Timer and watchdog feed/expiry hardware-passed | fs and trap symbolication hardware-passed; Cargo runner software-passed | Existing installed first stage preserved |
| Q343/D121BAV NOR | Startup sequencing unchanged | Startup sequencing unchanged | Updated multitouch image warm/cold startup and BOOT recovery hardware-passed | Updated startup, graphics/timers, reset/watchdog, real libraries and saved files hardware-passed | Deployment/restoration hardware-passed on updated runtime | Both foreign images have warm boot, cold start and BOOT-to-ROM hardware evidence |
| Synthetic D121BBV/UART2 | Build-only | Build-only | Build-only | Build-only | Custom profile checks | No physical qualification |

Do not mark hardware cells passed until exact artifacts, captures and observed
results are added below. Keep the old cleanup timeout explicitly unresolved if
longer runs do not reproduce it.

## Baseline reliability results

The installed ABI-6 firmware completed 12 rounds, 36 package deployments and
36 immediate reset/reconnect cycles in 1709.521 seconds. Original managed files
and saved-file sentinels matched after cleanup. See the
[full soak capture](q343-runtime-soak-2026-10-31.log). The
[first attempt](q343-runtime-soak-initial-2026-10-31.log) stopped before package
writes when its 64-batch GC command exceeded the ordinary response deadline.

A separate [GC timing run](q343-gc-timing-2026-10-31.log) measured 131, 862,
4536 and 20054 milliseconds of device execution for 1, 4, 16 and 64 batches.
The 64-batch result explains that test's 15-second deadline failure. It does
not establish the cause of the older deployment-cleanup timeout. No ordinary
filesystem deadline was increased and no filesystem mutation is retried blindly.

The pinned micropython-lib defaultdict initially failed because it calls
`object.__new__`. Enabling upstream `MICROPY_CPYTHON_COMPAT` supplies that method;
the actual defaultdict and operator packages now execute on the native VM.
Adafruit GFX also required the standard public Print headers, newlib's `abs`,
and C++ pure/deleted-virtual trap hooks. Those additions link the actual library.

The [public file-command capture](q343-application-files-2026-10-31.log) passed
binary upload/download, both overwrite refusals, explicit replacement, removal,
and execution of an uploaded filesystem `/main.py`. The test removed its own
main/marker/data files, preserved the saved-file sentinel and restarted the
original frozen demo. It ran against the existing ABI-6 firmware, so this host
workflow does not require a firmware rebuild on that baseline.

Software checks passed the full shared HAL/generated-board suite, C ABI/header
checks, native MicroPython lifetime/timer/framebuf tests, RV32 DWARF fixture,
dependency audit, target runtime builds and reproducible foreign application
builds. Reproducibility compared fresh build directories on this host; it does
not establish byte equality across different operating systems.

## Framebuffer/timer RAM execution

`examples/micropython/framebuffer` uploaded and completed its 240-frame loop,
printing `FRAMEBUF TIMER PASS 160` before returning to the friendly REPL.
Application SHA-256:
`f95f8e49b07ff612f1b9dd46e7623b430f005c9bbd30ef8a570a5834f508caa3`.
See [the raw capture](q343-framebuf-timer-2026-10-31.log). This exercised actual
presentation, upstream text/scrolling, GC and periodic callbacks. Visual
confirmation is recorded separately; the serial result alone is not a visual
comparison of the panel contents. Flash and filesystem were not changed.

The first follow-up raw-REPL check could import gc/time/machine/weird but could
not resolve framebuf, Timer or reset_flags. The owner reported no intervening
RESET or reconnect. This is an unresolved target failure, not a passing soft
reset result. The next diagnostic uploads the same checked RAM image and tests
imports before reset, after a VM reset on the same connection, and after port
reopen. The native suite does not reproduce this target behavior.

The final relocated-project check passed both real-library projects and all four
runtime/custom-board builds. The symbol check also executed Cargo's actual
runner for generated Rust and Embassy projects, rejecting a directory supplied
as the serial port before any hardware access.

On November 1 the owner confirmed that framebuffer text and animation looked
correct. The [same-connection diagnostic](q343-ram-reset-identity-2026-11-01.log)
then resolved framebuf/Timer both before and after raw VM soft reset. The machine
module address matched the RAM ELF in both cases. Imports failed only after
closing and reopening the host serial port. This narrows the failure to the
serial session transition; it is not evidence of a broken VM soft reset.

The OS terminal had HUPCL enabled. POSIX defines that flag as hang-up on last
close, and serialport 4.10.1 preserves it. The candidate fix disables HUPCL through
rustix on macOS/Linux while retaining explicit deasserted DTR/RTS. A pseudo-TTY
test verifies other terminal modes are unchanged. Physical repeat acceptance is
still required before attributing the target reset to that flag.
References: [termios](https://www.man7.org/linux/man-pages/man3/termios.3.html),
[serialport TTY source](https://docs.rs/serialport/4.10.1/src/serialport/posix/tty.rs.html).

The first HUPCL attempt did not reach ROM upload. Changing termios restored
macOS's placeholder speed, so the shared opener now reapplies the requested baud
through serialport after changing flags. This follows serialport's macOS
`IOSSIOSPEED` handling. The subsequent passive and initiated handshakes also did
not reach upload; a repeat is listening on an already-open descriptor before
physical BOOT/RESET. No flash writes occurred in these attempts.

The opener is shared by Weirdo, the internal REPL checker and the cold-boot
capture. Host tests passed 65 CLI tests plus the library/pseudo-TTY tests, and the
internal tools compile with the shared implementation. Hardware reconnection
acceptance is still pending; HUPCL is a tested hypothesis, not a confirmed fix.

The DWARF fixture now uses `-g1`, matching foreign application builds. This
exposed missing function names when line tables existed without function DIEs.
The decoder now uses the ELF symbol table and upstream demangling as a fallback.
The updated fixture and both actual Cargo runner checks pass.

Disabling [HUPCL alone](q343-hangup-alone-2026-11-01.log) did not preserve the
RAM application on reopen. The [modem-line diagnostic](q343-modem-policy-2026-11-01.log)
then compared live Python globals without issuing a VM reset. Preserving both
lines and holding DTR asserted each retained a nonce; explicitly deasserting
both lines lost it. Generic opening now leaves DTR/RTS unchanged, also retaining
the HUPCL/baud handling above. It does not promise that every USB driver avoids
open-time glitches, nor implement an automatic board-reset protocol.

The actual shared opener passed [ten consecutive live reconnects](q343-serial-session-preserved-2026-11-01.log)
with the nonce intact, then restarted the original installed application. A
repeat on the RAM image is pending. This corrects earlier documentation that
required deasserted control lines; those statements were based on incomplete
reconnection evidence. The older deployment-cleanup timeout remains separate.

The [RAM-image repeat](q343-ram-preserve-lines-2026-11-01.log) passed with the
DTR/RTS-preserving opener. framebuf and Timer resolved before VM reset, after VM
reset, and after five close/reopen cycles. The machine-module identity matched
throughout. The framebuffer loop again reported 160 callbacks. The installed
Weirdo binary and internal serial tools now use this same opening policy.

The [target graphics/timer API check](q343-graphics-timers-2026-11-01.log) passed
clipped RGB565 presentation, short-buffer refusal, display close/reopen, one-shot
and periodic timers, GC rooting, deinit and cancellation across raw VM reset.
An earlier test printed at 1 kHz from its callback and interleaved raw-REPL
framing. That test was corrected to use a silent state update. A dedicated
[control-byte recovery](q343-timer-console-recovery-2026-11-01.log) successfully
reset the VM and restored framebuf/Timer imports without a physical reset.
This is not a promise that arbitrary callback stdout preserves tool protocols.

## Watchdog RAM acceptance

The [MicroPython watchdog probe](q343-watchdog-2026-11-01.log), WAPP SHA-256
`2273ac197de2fceb19b311aa2b4e770215c28380f15f128274c8e49399acfe6e`,
fed a nominal two-second watchdog eight times at half-second intervals. After
`WDT_EXPIRE_NEXT`, the chip restarted through the installed NOR loader and
reported `NOR VERIFIED; EXEC`, `PSRAM RUNTIME OK` and `PSRAM ADOPT OK`.
This qualifies feeding and expiry through the shared HAL and MicroPython WDT
binding. It does not measure oscillator accuracy or qualify explicit reset APIs.
The probe did not program flash or write application files.

The [post-expiry console check](q343-watchdog-return-repl-2026-11-01.log)
passed interrupts, serial break handling, input, GC, raw REPL, repeated soft
reset, display/touch ownership and the existing storage sentinel. The checker
then restarted the installed demo. Arduino watchdog behavior, explicit reset
APIs and watchdog persistence across VM reset remain separate checks.

## Arduino GFX, watchdog and source decoding

The first combined RAM probe, WAPP SHA-256
`3104ecee4e27b1acad76083556efd032125e3502522050a09761c4fa14cc7c6b`,
passed CRC32's known vector and drew through Adafruit GFX. Its
[raw capture](q343-arduino-gfx-watchdog-2026-11-01.log) includes one- and
three-contact reports and zero-contact releases. The owner reported that it was
extremely laggy, so this run **failed responsiveness acceptance**.

After its timed run, the deliberate illegal instruction produced
`PSRAM TRAP cause=38000002 pc=400100fe value=00000000`. The
[annotated capture](q343-arduino-gfx-watchdog-annotated-2026-11-01.log)
resolved the PC to `fault_site()` and the compiled `sketch/main.cpp:10:47`.
The watchdog was fed throughout the run, stopped at the trap and restarted the
installed NOR application, which reached `PSRAM ADOPT OK`. This qualifies the
Arduino feed/expiry binding and actual hardware trap symbolication, independently
of the graphics performance failure.

Inspection found that this probe omitted the 396 MHz override used by the
responsive examples. It also cleared most of a framebuffer per report and used
GFX's default per-pixel line routines. The retry selects 396 MHz, overrides fast
line operations, uses per-buffer marker histories and reports drawing/present
timings at most once per second. Its performance still requires a physical run.

The [revised GFX capture](q343-arduino-gfx-responsive-2026-11-01.log), WAPP SHA-256
`7dd1aba7079f8ff981fb1698d2d0e5c7b91ea2fcdc426d8c02e82c44af82be1d`,
measured a 226405 us full-screen clear at 396 MHz. Sampled dirty redraws took
about 4470 us for one contact and 16092 us for three; total drawing/presentation
was about 22–40 ms. Four-contact samples reached about 54 ms total. These are
observed samples, not worst-case latency guarantees. The owner confirmed that
multiple fingers followed responsively and released cleanly. This run passes
the GFX touch interaction check that the original probe failed.

The revised probe also trapped at `pc=4001013e`. The matching ELF resolved
`fault_site()` to line 18 of its compiled sketch, then watchdog expiry booted the
installed MicroPython image successfully. The decoder currently reports the
compiler's source path, which for Arduino points into the temporary sketch
directory; the function and line remain useful, but that temporary file may
have been removed after the build.

## Updated persistent MicroPython image

The [persistent flash capture](q343-runtime-expanded-flash-2026-11-01.log)
records successful programming and read-back verification of the updated
MicroPython application and required recovery loader. Application WAPP SHA-256:
`e955e91b12a61c1bf7cf72e58ec9c0f9e1161b6866226780e8ef8373cd8f32fe`.
The filesystem partition at `0x240000..0x1000000` was excluded from programming.
Final startup, saved-file, reset, library and recovery checks follow this flash;
programming success alone does not qualify them.

The first requested RESET produced repeated ROM-loader `A` handshake bytes,
without the NOR/MicroPython startup markers. The checker remained receive-only
while waiting for another RESET with BOOT released. This is not a normal-startup
pass and did not trigger another flash write.

The subsequent RESET booted normally. The
[startup checker](q343-runtime-expanded-startup-2026-11-01.log) passed REPL,
serial break, input/interrupt handling, GC, peripheral type imports, scheduler,
repeated soft reset, display/touch ownership and the saved-file sentinel.
The [persistent graphics/timer test](q343-runtime-expanded-graphics-timers-2026-11-01.log)
passed the same framebuf/Timer checks as the RAM image.

The [reset-services test](q343-runtime-expanded-reset-services-2026-11-01.log)
then passed `machine.reset()` with verified NOR startup, and a five-second
watchdog which survived VM reset and expired into another verified NOR startup.
Raw WRI flags were 1281 before and after these tests. The watchdog bit was set,
but because these flags are sticky this does not prove a newly set bit for each
individual reset. Both saved-file sentinels remained unchanged. The test
requested normal demo startup afterward.

The [actual Python library test](q343-runtime-expanded-python-libraries-2026-11-01.log)
deployed pinned micropython-lib `defaultdict` and `operator`, tracked 244 touch
reports across five contact IDs, drew the counter through upstream framebuf and
round-tripped its counts through LittleFS. The owner reported working interaction
followed by a stopped count of 244, matching the deliberate 30-second endpoint.
The test restored the original package set, removed its probe files, verified
both saved-file sentinels and restarted the demo. All 336 traced filesystem
operations completed; the slowest was 2676 ms. Total test duration was 242.55 s.
This successful cleanup does not establish the cause of the historical timeout.

The [updated-image bytecode regression](q343-runtime-expanded-mpy-2026-11-01.log)
passed in 179.79 s: bytecode-only install/update, nested imports, classes,
closures, exceptions, GC, VM reset, all four incompatible-header refusals and
unchanged saved files. Expected CLI errors in the capture are negative cases;
each was followed by verification that the package and manifest were unchanged.
The v2 fixture remains installed for the final physical cold-start import test.

The final flashed recovery loader passed the
[read-only ROM query](q343-runtime-expanded-recovery-2026-11-01.log) after the
physical BOOT/RESET sequence. It answered at boot stage 0; no flash writes were
performed by this check. This tests the required early firmware recovery hook
on the installed image, separately from normal startup.

The [cold-start capture](q343-runtime-expanded-cold-2026-11-01.log) observed
`NOR VERIFIED; EXEC`, `PSRAM RUNTIME OK` and `PSRAM ADOPT OK` after USB removal
and reconnection without BOOT or RESET. The owner confirmed normal multitouch
tracking immediately after reconnection. The receive-only capture completed
without a reported reconnect gap. The first-stage banner may precede USB serial
availability; the captured verified handoff plus the physical observation
establish normal cold startup of the installed image.

The [post-cold-start import test](q343-runtime-expanded-cold-import-2026-11-01.log)
passed bytecode-only v2 import and the saved-file check. The
[explicit fixture cleanup](q343-runtime-expanded-mpy-cleanup-2026-11-01.log)
then removed only its two managed bytecode files and retained the original
compatibility bootstrap. The updated image also passed the full
[application-file regression](q343-runtime-expanded-files-2026-11-01.log),
including binary transfer, overwrite refusal, replacement, temporary filesystem
main.py startup, cleanup and saved-file preservation.

The [raw-paste regression](q343-runtime-expanded-raw-paste-2026-11-01.log)
passed 36 GC/transfer cases with payload sizes spanning 31 to 4096 bytes. The
[final-image soak](q343-runtime-expanded-soak-2026-11-01.log) then passed six
complete rounds, 18 deployments and 18 immediate reset/reconnects in 854.57 s.
All original packages and both saved-file sentinels matched. Its 1305 traced
filesystem operations completed; the longest was a 4084 ms rename. No ordinary
command timeout was increased. Together with the earlier baseline, this is 54
deployment/reconnect cycles across about 43 minutes of soak execution.

The separate final console checker timed out without receiving bytes when
launched immediately after the soak's final friendly soft reset. The failed
[raw capture](q343-runtime-expanded-final-repl-2026-11-01.log) is empty; the
[host error](q343-runtime-expanded-final-repl-timeout-host-2026-11-01.log) records
the prompt deadline. The
[normal CLI connection path](q343-runtime-expanded-after-checker-timeout-2026-11-01.log)
then attached without any physical reset and passed ten live nonce-preserving
reopens. The internal checker used a single connection interrupt, unlike the
CLI's bounded control-byte retry. Its connection synchronization now retries
only control bytes for up to 15 seconds and preserves genuine transport errors;
Python commands and filesystem mutations are never replayed. Three consecutive
checker runs are the targeted acceptance for this tooling correction. This does
not identify the historical deployment-cleanup timeout's cause.

The corrected checker passed three consecutive runs, each ending in a friendly
VM reset and an immediate new host connection:
[first](q343-runtime-expanded-final-repl-retry-1-host-2026-11-01.log),
[second](q343-runtime-expanded-final-repl-retry-2-host-2026-11-01.log),
[third](q343-runtime-expanded-final-repl-retry-3-host-2026-11-01.log).
Each passed serial-break recovery, input/interrupt handling, GC, raw REPL,
repeated VM reset, peripheral types, scheduler, display/touch ownership and saved
files. These runs did not require the retry timeout to fire; the connection
sequence itself now includes the same redundant control bytes as the CLI.
The normal frozen touch demo was restarted at the end. No additional firmware
programming occurred after the recorded persistent image.

## Completion and limits

All six requested areas have implementations and the current-board acceptance
described above. The older cleanup timeout remains unexplained because its log
does not identify the operation and neither soak reproduced it. Tracing and
protocol error context are in place for a recurrence; it is not marked fixed.
Calendar RTC remains unsupported after the D121 register review. Watchdog
timeout precision, SPI/PWM waveforms, ADC accuracy, physical power loss during
NOR programming and a second PCB remain outside this hardware evidence.
Arduino NOR builds passed software checks. Follow-up execution checks are
recorded below as they complete.

## Follow-up review on 2026-11-01

### Original Arduino source locations

Arduino build staging now maps DWARF locations back to the project's canonical
source directory. It handles direct/copied sketch paths, macOS `/private/var`
canonicalization and the `main.ino` to `sketch.ino` rename. These are debug-only
prefix maps; they do not change `__FILE__` strings or application bytes.

`scripts/check-symbols.sh` passed actual C++ and `.ino` builds in paths containing
spaces. Each resolved `fault_site` to the original source file and line. A second
build in a fresh native temporary directory produced identical WAPP bytes for
each project. The existing real RV32 fixture and generated Rust/Embassy Cargo
runner checks also passed. This supersedes the temporary source-path limitation
recorded in the earlier hardware trap test.

### D12x calendar RTC evidence

The [current D12x user manual](https://aicdoc.artinchip.com/out/downloads/D12x_User_Manual.pdf)
was downloaded and examined. Version 1.7.4 is dated 2026-07-17, SHA-256
`23ad068a01dcb10c22043b5116a5e2188db31f574954a197631b79265b12638f`.
PDF page 18 lists WDOG, WRI, SID and GTC, with no calendar RTC address block.
Page 183 defines `RTC_POR_FLAG` in WRI. The manual has no calendar RTC programming
chapter. The glossary/reset-flag mentions are insufficient to implement one.

The [older manual](https://www.artinchip.com/knowledge/oxy_ex-1/out/download-doc/D12x_User_Manual.pdf),
version 1.6 dated 2024-05-31, has SHA-256
`e60c0c8e4aad027c66b65a0ecfca624ec6cc145baceff0e54958cb5c1d073d7c`.
It mentions RTC interrupt 50 but likewise supplies no calendar register contract.
The pinned D12x SDK address map and chip Kconfig do not supply that missing
contract. D12x Pro documentation describes a different product family and is not
evidence for D121BAV. RTC therefore remains unavailable across runtimes.
The subsequent [RTC investigation](d121-rtc-2026-11-01.md) adds the vendor's
external RTC reference circuit, pinout review, SDK contradictions and the Q343
factory log. It also records the newly identified watchdog clock discrepancy.

### Direct Arduino reset

The RAM-only `arduino-reset/` probe has WAPP SHA-256
`49ac911c41db0095a1281c58779d919678b6b2bdf48b9a345a6926580e8e759d`.
Its [capture](q343-arduino-direct-reset-2026-11-01.log) reports
`ARDUINO_RESET_FLAGS 257`, `ARDUINO_RESET_NEXT`, then `WEIRDO NOR BOOT V1`,
`NOR VERIFIED; EXEC`, `PSRAM RUNTIME OK` and `PSRAM ADOPT OK` from the installed
MicroPython image. The direct public `weird::reset()` wrapper did not return.
The probe did not program flash or modify saved files.
The subsequent [REPL check](q343-after-arduino-reset-repl-2026-11-01.log)
passed console input, GC, raw REPL, repeated soft reset, device ownership and
the saved-file sentinel, then restarted the touch demo.

### Cleanup investigation conclusion

The follow-up inspected the historical raw log, REPL command framing, transaction
commit/cleanup ordering and interrupted-recovery tests. Cleanup removes backups
before the journal/commit markers and removes the owner last. Once the committed
marker is durable, reconnect recovery finishes cleanup without rolling back the
new package set. An empty directory left after owner removal is recoverable.
Transport failures stop further mutations; no lost response triggers a replay.

No new cause is established for the historical timeout. The 54 deployment cycles
and operation-level traces above cover install, update and removal on both
baseline and final firmware. Fault-injection tests cover interruption at every
mutation and interruption during recovery itself. More identical runs would not
identify an unrecorded command. Preserve the issue as unreproduced and capture
`WEIRDO_TRACE_DEPLOY=1` plus protocol-phase context if it recurs.

### Follow-up software checks

After the source-path fix, Weirdo's 65 host binary tests and five library tests
passed, with 20 hardware/fixture tests left opt-in. Clippy with warnings denied,
root/internal-tool formatting and `git diff --check` passed. The complete foreign
project suite passed relocated Arduino/MicroPython projects, pinned upstream
libraries, synthetic D121BBV builds for all four runtimes, RAM/NOR loader builds
and wrong-identity refusal. The updated CLI was installed locally.

The public Arduino multitouch NOR image was programmed and verified in the
[follow-up flash capture](q343-arduino-persistent-followup-flash-2026-11-01.log).
Warm startup, cold startup and BOOT recovery passed.
Its WAPP SHA-256 is
`6b66c876e2a591d1a952d9a25f487240403ba9fac922b880d6e7682a152ccc73`;
the first-stage AIC SHA-256 is
`8e3ab6375c3380e41dc0b594f20a9447e5c995dfa4f38e3856d61e664ed6536b`.
The currently installed MicroPython application and first-stage artifacts were
preserved locally with the hashes recorded above for restoration after that test.

The [Arduino warm-start capture](q343-arduino-persistent-followup-warm-2026-11-01.log)
recorded `WEIRDO NOR BOOT V1`, `NOR VERIFIED; EXEC`, `PSRAM RUNTIME OK` and
`PSRAM ADOPT OK` after RESET without BOOT. The owner confirmed responsive
multitouch and clean marker removal on release. The receive-only monitor was
then stopped to release the port for the cold-start capture.

The [Arduino cold-start capture](q343-arduino-persistent-followup-cold-2026-11-01.log)
detected USB removal and reconnection, then recorded `NOR VERIFIED; EXEC`,
`PSRAM RUNTIME OK` and `PSRAM ADOPT OK`. The initial NOR banner preceded USB
enumeration and was not captured. The owner confirmed that, without pressing
BOOT or RESET, multitouch started responsively and markers disappeared cleanly.

The [Arduino recovery query](q343-arduino-persistent-followup-recovery-2026-11-01.log)
answered with ROM boot stage 0 after BOOT/RESET. This query made no flash writes.
The preserved MicroPython application was then selected for restoration using
the public CLI, with the filesystem partition excluded from programming.

The [MicroPython restoration](q343-micropython-followup-restore-2026-11-01.log)
completed flash verification. The application is the preserved WAPP
`e955e91b12a61c1bf7cf72e58ec9c0f9e1161b6866226780e8ef8373cd8f32fe`.
The CLI rebuilt its required first stage from the current bundled SDK; that AIC
has SHA-256 `09cd6c832435f0ec6b23524babf87d83dc391bd241e2118d664d9711fc188c2b`.
It is not byte-identical to the preserved older first stage. The restored
combination's [warm-start and REPL check](q343-micropython-followup-restored-repl-2026-11-01.log)
passed verified NOR startup, PSRAM adoption, interrupt/input handling, GC, raw
REPL, repeated soft reset, display/touch handle reopening and the saved-file
sentinel. The checker restarted the normal touch demo. The restored combination's
[recovery query](q343-micropython-followup-restored-recovery-2026-11-01.log) then
answered with ROM boot stage 0 after BOOT/RESET, without flash writes.
The final [cold-start capture](q343-micropython-followup-restored-cold-2026-11-01.log)
detected USB removal/reconnection and recorded `NOR VERIFIED; EXEC`,
`PSRAM RUNTIME OK` and `PSRAM ADOPT OK`. The owner confirmed responsive, clean
multitouch after reconnecting without BOOT or RESET. The capture completed and
released the port. MicroPython is left installed and running with its filesystem
preserved.

## Final review disposition

The follow-up closes Arduino source-path mapping, direct reset and updated NOR
warm/cold/recovery acceptance, and verifies restoration of MicroPython. Host,
cross-runtime and hardware evidence is recorded above. No firmware changes were
made after these final captures.

The historical deployment-cleanup timeout remains unreproduced, with its cause
unknown. D121BAV has no supported internal calendar RTC; external hardware or a
separate software wall-clock service is required. The RTC investigation also
identified a watchdog tick-rate discrepancy that remains a separate correction
and requalification task. This change does not claim calibrated watchdog timing.
