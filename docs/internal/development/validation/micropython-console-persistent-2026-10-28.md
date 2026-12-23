# MicroPython persistent boot and console

Target: Guition JC4827Q343, D121BAV, configured CPU 396 MHz, uncached
4 MiB PSRAM, 16 MiB Puya NOR, `/dev/cu.usbserial-110`.

Status: the normal `66e12c9f...` application passed USB cold boot and full serial
console acceptance, including deliberate break recovery and repeated soft reset.
Its NOR first stage is byte-identical to the physically recovery-tested
`500f77e4...` artifact. The first input byte after cold startup or break can still
be lost to a receive error; connection synchronization uses upstream mpremote's
CR/Ctrl-C sequence. Single Ctrl-C works during normal loops and sleeps. The
sections below preserve failed probes, diagnostic results and exact image hashes.

## Implementation

The MicroPython port now uses upstream `interrupt_char.c`, the keyboard
exception, VM branch hooks and the internal event hook. Nonblocking console
reads go through the existing Rust ABI. A bounded 32-byte poll schedules Ctrl-C
and retains ordinary input in upstream's 256-byte ring buffer. A full buffer
drops new ordinary bytes but still recognizes the configured interrupt byte.
No ISR, DMA ownership or register implementation was added to the C port.

Only MicroPython raises the pending exception. All Rust calls have returned
first, including drawing, touch reads, console writes and delays. The delay
adapter uses at most 1 ms Rust calls before checking events. Native hardware
operations retain their existing completion/timeout behavior. VM-only infinite
loops poll at branch points. Frozen `main.py` permits keyboard interruption.

Friendly soft reset reinitializes the GC/VM and reruns frozen `main.py`. Raw
soft reset stays in raw REPL without running the demo. The Rust-owned console,
display and touch controller survive soft reset; PSRAM is not retrained. The
port enables upstream `input()` and `micropython.kbd_intr()` in addition to time.
It still has no mounted filesystem or general `machine` interfaces.

The existing shared NOR stage supplies mandatory early BOOT recovery and
application integrity checks. `weirdo flash` can now build the selected project
when no image is supplied; `--bin` still requires an explicit verified dump.
RAM environments are rejected before build/port access. The MicroPython example
selects 396 MHz for both its RAM and persistent profiles. The first stage and
application identities include the clock and explicit flash partition layout.

## Software checks

Passed on this host:

- `cargo test --locked -p weirdo -p weird-board-config -p weird-app-image`
- `cargo clippy --locked -p weirdo --all-targets -- -D warnings`
- `scripts/check.sh`
- `scripts/check-ffi.sh`
- `scripts/check-foreign-runtimes.sh`, including `scripts/check-loader.sh`
- `scripts/check-foreign-projects.sh`, copied Arduino and MicroPython RAM/NOR
  projects, source bundling, partition identity and unsupported requests
- Internal `weird-repl-check` build and Clippy with warnings denied
- `git diff --check`

The upstream runtime check used target headers from the project-managed
newlib `newlib/libc/include` and Homebrew LLVM 22. User builds used only the
managed toolchain release `2026.10.28` through Weirdo.

The updated CLI was installed at `/build/user/.cargo/bin/weirdo`. Its bundled SDK
is `020fda0b5654bbab64d779e38f292b1234384c90becf8ff37a20e31716d96f51`.
An installed-CLI build of `examples/micropython/multitouch`, `q343-flash`, produced:

| Artifact | Bytes | SHA-256 |
| --- | ---: | --- |
| `application.wapp` | 122072 | `dd0ab0e5f51864c9848b3e4ffe8286cfee2f1cc2b07f9e0e1bd6a9e00b33fbb5` |
| `d121bav-nor-loader.aic` | 13840 | `39a6dceca2e4440a51bb29b9749068e7cf25ed43b5ef7fa7ad4dfc741f704fdc` |

Builds validate layout, identity, recovery markers, unresolved symbols and the
absence of unsupported PSRAM AMO instructions. Earlier runtime artifacts are
not acceptance for these new images.

## Physical acceptance remaining

1. Install through `weirdo --env q343-flash flash --initiate` and record complete
   readback verification. No automatic backup. The verified factory dump and SD
   recovery route are recorded in [persistent qualification](foreign-persistent-2026-10-28.md).
2. Start `weird-repl-check --wait-boot`, tap RESET without BOOT, and capture NOR
   verification, PSRAM adoption, demo interruption, expression/GC checks, pure
   loop and sleep interrupts, queued input, buffer overflow, custom interrupt
   character, raw REPL and three friendly soft resets.
3. Verify normal boot after disconnect/reconnect separately from warm reset.
4. Hold BOOT across RESET with the demo installed, then verify ROM entry. The
   demo's non-returning main loop must not prevent this early recovery path.
5. Restart the demo and record the user's visible display/touch result.

The serial probe is at `runtime-probes/repl-check.rs` and leaves the device at
the friendly REPL. It does not flash or upload. It rejects existing capture
paths and uses bounded waits; no result above implies a physical pass.

## Persistent installation

After the owner's BOOT/RESET confirmation, the installed CLI ran
`weirdo --env q343-flash --port /dev/cu.usbserial-110 flash --initiate` from the
MicroPython example. The command built the application, uploaded and verified
the 15,376-byte SRAM flash agent, identified NOR and negotiated 460800 baud.
It programmed/read back application sectors at `0x40000..0x5e000` and first-stage
sectors at `0x00000..0x04000`, writing each header sector last, and exited zero
with `Flash verified`. No automatic dump was made.

The rebuilt installed application is 122,072 bytes, SHA-256
`aa33e45177d2d676ae4e04a4f38e7755d9f9ddb2c6003dbed96feef12cf74f42`.
The first-stage digest remains
`39a6dceca2e4440a51bb29b9749068e7cf25ed43b5ef7fa7ad4dfc741f704fdc`.
The earlier build hash above identifies a different build, not the programmed
artifact. Evidence: [programming transcript](jc4827q343-micropython-persistent-program-2026-10-28.log).
The serial acceptance probe was started before requesting RESET without BOOT.

The initial 120-second startup capture expired without receiving any bytes.
Its transcript does not establish whether reset occurred within that window.
The owner subsequently reported touch squares on the display after normal
RESET. A read-only ROM query while the application was active got no response,
as expected for application mode; that is not evidence of a failed boot.

The owner then held BOOT across RESET. `weirdo info --initiate` succeeded and
reported boot stage 0 without any flash operation. This establishes early
recovery on the installed persistent artifact. Evidence:
[ROM query](jc4827q343-micropython-persistent-recovery-2026-10-28.log).
The capture was restarted with a 600-second manual-reset window before asking
for another normal RESET. REPL assertions still use short bounded deadlines.

## Console failure and candidate UART initialization fix

The second reset produced only a NUL byte in the capture, not a loader banner.
The startup-wait probe was stopped with SIGINT to release its port. A separate
probe attached to the running application and sent Ctrl-C at 115200; it received
no response and timed out. Thus the visible demo and early BOOT recovery passed,
but the installed image's serial console did not. The pending REPL assertions
must not be counted as passed.

Inspection found that `Uart::try_new` directly wrote DLAB/divisors into inherited
UART state, while the previously qualified `set_baud` reset the owned controller
and used CHCFG_AT_BUSY/CHANGE_UPDATE. Both entry points now share the reset and
divisor-latch sequence. This is a candidate fix, not yet an established cause.
The change stays in the shared D121 driver and reaches Rust, Embassy, Arduino
and MicroPython without a runtime-specific register implementation.

The updated MicroPython application and NOR stage build at 122,200 and 14,096
bytes respectively. The foreign-runtime/loader checks pass. Shared checks are
running, and a manual BOOT/RESET was requested before installing this candidate.

The owner entered BOOT recovery and the UART candidate was installed successfully
using `WEIRDO_SDK` pointed at the checkout. The application SHA-256 is
`f33cd6e7cbf9f8fad7e00d22255897e6e2ffdb9e159af55deeea99c280a1bfcb`;
the NOR first-stage SHA-256 is
`500f77e49881e20bbefbcb22d5a60646532cbf06fab75df91a1ef862c2912bbe`.
The updated SRAM agent passed upload/readback and its 460800 baud handshake,
then verified the application and first-stage sectors. Programming exited zero.
See [candidate programming](jc4827q343-micropython-uart-init-program-2026-10-28.log).
The installed CLI was updated with the shared UART change too. The C ABI checks
passed again; no ABI layout changed. A receive-only capture is listening before
normal RESET, after which the probe will attach directly to the running VM.

## Console and final-image recovery acceptance

The UART-corrected image produced two complete startup sequences in the
[startup capture](jc4827q343-micropython-uart-init-startup-2026-10-28.log):
`WEIRDO NOR BOOT V1`, `NOR VERIFIED; EXEC`, `PSRAM ENTRY OK`,
`PSRAM RUNTIME OK`, `PSRAM ADOPT OK`. The owner confirmed that the square
followed their finger after normal RESET. The startup monitor was then stopped
with SIGINT to release its port; its exit 130 is intentional.

The first direct console probe still timed out because the internal helper
omitted explicit RTS deassertion. Unlike Weirdo, opening with `dtr_on_open(false)`
alone did not establish working transmit on this bridge. The helper now
deasserts both DTR and RTS, matching Weirdo's tested connection setup. No firmware
change or reset was required to obtain Ctrl-C and `>>>`. The existing public
`weirdo monitor` already applies both line settings.

That run reached Python evaluation but its allocation test used `bytearray`,
which this minimum-ROM-level port does not enable. The probe was corrected to
allocate lists using supported builtins, and to accept the upstream exception
format `KeyboardInterrupt: `. The source-only experiment to tolerate RX errors
and add a startup banner was reverted without being flashed. The installed
application remains the `f33cd6...` artifact above.

The corrected [console acceptance](jc4827q343-micropython-repl-acceptance-2026-10-28.log)
passed with exit zero:

- Ctrl-C to leave the demo and evaluate `6 * 7`.
- Allocation of 48 lists, GC while referenced, deletion and subsequent GC.
- Ctrl-C during a pure Python loop, `time.sleep_ms` and `weird.sleep_ms`.
- Queued input survives interruption; Ctrl-C works with the input ring full.
- `input()` and changing the interrupt character through `micropython.kbd_intr`.
- Raw REPL, raw soft reset without starting `main.py`, and code execution.
- Three friendly soft resets, each restarting the frozen demo, then interrupting
  it and confirming the display remains owned and reports `(480, 272)`.

After this pass the owner held BOOT across RESET. A read-only ROM query again
returned boot stage 0 on this exact installed artifact, without flash writes.
See [final-image recovery](jc4827q343-micropython-uart-init-recovery-2026-10-28.log).
The owner was then asked for a normal USB power cycle with BOOT released.

Shared HAL, C ABI, foreign runtime/loader and copied-project checks all passed
again after the UART change. The final serial probe also passes Clippy with
warnings denied. Actual Arduino persistent hardware acceptance remains separate.

| Consumer | Status |
| --- | --- |
| Rust / Embassy | Shared checks passed; no runtime change |
| Arduino | Copied RAM/NOR builds and loader checks passed; persistent hardware acceptance still pending |
| MicroPython RAM / NOR | RAM build passed; NOR startup, console and recovery passed before power cycle; cold-start console failure under correction |
| Custom boards / BBV foreign runtimes | Unsupported; validation retained |
| Weirdo / bundled SDK | Build-on-flash, installed CLI and copied project checks passed |
| Recovery | UART-corrected NOR stage returned to ROM boot stage 0; cold-start application correction pending |

## Power-cycle failure and serial receive errors

After the owner unplugged/reconnected USB with BOOT released, the first console
probe and a second attempt after startup both timed out. A ROM query also got
no handshake. The owner reported a frozen display, so this was not accepted as
a successful cold start. The timeout transcripts do not identify the faulting
instruction or prove a particular UART error occurred.

The port's polling hook still entered an infinite fatal loop on `WEIRD_IO`.
That status represents UART receive errors, whose damaged byte the HAL already
consumes. The port now preserves any valid prefix returned with that status,
discards the damaged byte, and continues polling. Invalid handles and other
programming errors remain fatal. No exception or callback crosses a Rust frame.

This candidate keeps the earlier UART initialization fix and the same NOR
first stage. The serial acceptance tool now sends a deliberate 50 ms break and
checks that the VM still accepts commands afterward. The updated runtime/loader
checks pass. Hardware acceptance will use a USB power cycle immediately after
programming, followed by the full REPL suite including the break test.

The owner entered BOOT recovery and the candidate was programmed with verified
readback. It is 122,200 bytes, SHA-256
`ebbd543cd7a78498679ac684191cf6b7bad5002a9fad1636143d721998f487dd`.
The NOR stage remains byte-for-byte identical to the recovery-tested image,
SHA-256 `500f77e49881e20bbefbcb22d5a60646532cbf06fab75df91a1ef862c2912bbe`.
The flash tool skipped its unchanged sectors. See
[receive-error candidate programming](jc4827q343-micropython-rx-error-program-2026-10-28.log).
The CLI's bundled SDK was updated too. The board was left in the flash agent
pending a requested USB power cycle; no normal RESET acceptance is inferred.

## Cold-start capture, October 29

The receive-error candidate also timed out on its first Ctrl-C probe after a
USB power cycle. The break test was not reached. This does not establish that
a UART receive error caused the cold-start failure.

The internal `weird-power-capture` tool waited for USB removal and reappearance,
then opened the port with DTR and RTS deasserted and recorded for 30 seconds.
It sent no serial data and made no flash changes. The
[capture](jc4827q343-micropython-power-capture-2026-10-29.log) contains:

```text
NOR VERIFIED; EXEC
PSRAM ENTRY OK
PSRAM RUNTIME OK
PSRAM ADOPT OK
```

The [subsequent REPL probe](jc4827q343-micropython-reconnect-repl-2026-10-29.log)
still timed out. Display, touch and VM initialization occur after the last
confirmed marker, so the capture alone cannot locate the stall within them.

An opt-in `WEIRD_STARTUP_TRACE=1` build adds checkpoints after touch reset,
framebuffer initialization, scanout initialization, touch identity, FFI install
and VM initialization. It built successfully at 122,392 bytes, SHA-256
`81e297d76cbde266a2682ea2b1f6c46134ef5055e710d46cc00cedb2655bc419`.
All six marker strings are present in the linked ELF. The NOR first stage
remains byte-identical to the recovery-tested `500f77e4...` image. This diagnostic
was subsequently installed after the owner entered BOOT recovery. The flash
agent identified NOR `[85, 20, 18]`, passed its 460800-baud handshake and verified
all changed application sectors, including the header sector last. Programming
exited zero; see the [trace programming capture](jc4827q343-micropython-startup-trace-program-2026-10-29.log).

The [traced cold boot](jc4827q343-micropython-startup-trace-cold-2026-10-29.log)
reached all six checkpoints, including `STARTUP VM ready`. The
[console probe](jc4827q343-micropython-startup-trace-repl-2026-10-29.log) then timed
out on its initial Ctrl-C. The owner confirmed that colored squares still
followed their fingers. This establishes that the application loop runs; the
absence of a REPL response alone was insufficient evidence of a startup stall.

The next optional diagnostic counts VM console polls, received bytes, receive
errors and recognized interrupt characters. Once per second it reports those
counters and non-consuming UART configuration/FIFO-count registers. It does not
read the RX data register or clear-on-read line status outside the owned driver.
The private diagnostic entry runs only after all Rust ABI borrows have returned.
Ordinary builds omit it. This is diagnostic instrumentation, not a console fix.
The console-trace application builds and passes linked-image validation at
123,272 bytes, SHA-256
`0756355917008f35a2d5dc913acdb31c08f781c92fb285e1a30017e1341161c4`.
After the owner entered BOOT recovery, the console-trace image was programmed
and verified with exit zero. See the [programming capture](jc4827q343-micropython-console-trace-program-2026-10-29.log).
The next capture waits for USB removal/reconnection, records 30 seconds of
startup and counters, then releases the port to the console acceptance probe.
No further flash writes occur during those checks.

## Console trace and host synchronization

The [console-trace cold boot](jc4827q343-micropython-console-trace-cold-2026-10-29.log)
showed ongoing VM polling with interrupt character 3 and no received bytes or
errors before host transmission. The [first probe](jc4827q343-micropython-console-trace-repl-2026-10-29.log)
sent a single Ctrl-C. The error count increased to one while received-byte and
interrupt counts stayed zero. The VM kept polling. A
[second connection](jc4827q343-micropython-console-trace-repl-retry-2026-10-29.log)
interrupted the demo and evaluated `6 * 7` without a reset. It then failed on
the single Ctrl-C following a deliberate break. A
[200 ms settling interval](jc4827q343-micropython-console-trace-repl-settle-2026-10-29.log)
alone did not fix that post-break failure.

The helper now uses CR/Ctrl-C for connection and post-break synchronization,
matching [upstream mpremote at the pinned revision](https://github.com/micropython/micropython/blob/0fd6c573ea815774668bbb16b8e197c8822368b2/tools/mpremote/mpremote/transport_serial.py#L178).
Normal loop/sleep interruption checks still send one Ctrl-C. The
[synchronized probe](jc4827q343-micropython-console-trace-repl-sync-2026-10-29.log)
passed evaluation, break recovery, GC, loop/sleep interruption, queued/overflowing
input, `input()` and alternate interrupt characters. It reached raw REPL and
soft reset, but the exact protocol assertion failed because the diagnostic
inserted `STARTUP VM ready` between the soft-reboot banner and raw prompt.
This is a partial pass, not full console acceptance.

The observations establish that receive errors no longer stop the VM. They do
not identify which physical signal or UART error bit damaged the first byte.
The first-byte loss remains documented; it is not counted as a fixed UART fault.

A normal build with `WEIRD_STARTUP_TRACE` unset completed at 122,200 bytes,
SHA-256 `66e12c9f1c022f683a1a45a75086f026df6848b4d78900c4b520959bf7177712`.
The linked ELF contains no optional VM/startup/poll trace markers. The NOR stage
is still the recovery-tested `500f77e4...` artifact. This build awaits
installation and a full cold-start console acceptance run. Both internal host
tools pass formatting and Clippy with warnings denied.

The owner entered BOOT recovery and the normal `66e12c9f...` image was installed
with verified readback and exit zero. The
[programming transcript](jc4827q343-micropython-console-final-program-2026-10-29.log)
records the agent upload, baud handshake and application sector verification.
The reconnecting capture and subsequent synchronized REPL acceptance test are
prepared for a USB power cycle. This records installation only; cold-start and
full console acceptance on this exact image are still pending.

## Final normal-image cold-boot acceptance

After USB removal and reconnection with BOOT released and recovery SD removed,
the [normal-image capture](jc4827q343-micropython-console-final-cold-2026-10-29.log)
observed NOR verification, PSRAM entry, runtime setup and memory adoption.
The listener released the port after 30 seconds. The synchronized
[console acceptance](jc4827q343-micropython-console-final-repl-2026-10-29.log)
then passed with exit zero on application SHA-256
`66e12c9f1c022f683a1a45a75086f026df6848b4d78900c4b520959bf7177712`:

- Python evaluation and GC with live allocations.
- Recovery from a deliberate 50 ms serial break using CR/Ctrl-C synchronization.
- Single Ctrl-C during a Python loop, `time.sleep_ms` and `weird.sleep_ms`.
- Queued input, a full receive ring, `input()` and a custom interrupt character.
- Raw REPL, raw soft reset without starting the demo, and subsequent evaluation.
- Three friendly soft resets, each restarting the frozen demo and returning to
  the REPL with the display still owned and reporting `(480, 272)`.

The probe left the device at the friendly prompt and closed its serial port.
The owner can attach using `weirdo monitor`; Ctrl-D restarts the frozen demo.
No optional startup or periodic console trace text appeared in this run.
After recording the completed pass, a port inventory no longer listed the USB
serial adapter. No further serial actions were attempted; the prompt state
above describes the end of the completed test, not a later reconnection.

| Consumer | Current qualification |
| --- | --- |
| Rust / Embassy | Shared checks passed earlier; no changes from console diagnostics |
| Arduino | RAM/NOR builds passed earlier; persistent hardware acceptance remains pending |
| MicroPython NOR | Normal image cold boot and complete console suite passed; touch tracking visually confirmed on the preceding traced build |
| Weirdo | Native upload and verified persistent programming passed; monitor uses the tested line settings |
| Recovery | Installed NOR-stage digest matches the stage physically tested with BOOT held; no new recovery implementation |
| Remaining limitation | First-byte receive error after cold startup/break; physical cause not established; CR/Ctrl-C synchronization verified |
