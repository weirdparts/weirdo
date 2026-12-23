# Portable MicroPython bytecode qualification — 2026-10-31

Scope: `.mpy` compatibility, deployment and execution on JC4827Q343/D121BAV.
Arduino IDE distribution and native project import/export are outside this work.

## Runtime correction

The initial hardware timing diagnostic found `sys.path` contained `_slash_lib`
instead of `/lib`. Merely referencing `MP_QSTR__slash_lib` lets the QSTR scanner
intern the identifier spelling. The port now declares `Q(/lib)` explicitly,
following upstream ports. `check-foreign-runtimes.sh` asserts that the generated
QSTR value is exactly `/lib`; compilation alone had not detected this error.

The initial startup checker also sent Ctrl-C immediately after PSRAM adoption,
before the VM established console input. After reattaching, console, break, GC,
input and raw reset checks worked; the fixed one-second application wait then
interrupted imports before the display global existed. The checker now allows
three seconds after adoption and friendly reset before interrupting the demo.
The diagnostic measured imports at 2 ms, display construction at 2 ms, touch
construction at 1 ms, and a full clear/present at 255 ms. These are individual
operations, not a complete power-on latency or touch-performance measurement.

The first bytecode acceptance run installed and imported both versions, then
timed out reconnecting after refusing the native-code header. Deployment's raw
REPL connector now uses the same 200 ms USB/UART settle delay as the established
console checker, and reports which connection phase fails. The retry repeats
the full acceptance sequence over the existing managed test package.
The settle delay did not revive the already-unresponsive VM; a physical RESET
was required. After that reset, eight consecutive reconnect/import/GC cycles
and the complete deployment/rejection sequence passed. This establishes the
tested behavior, not a definitive diagnosis of the earlier silent VM state.

## Artifacts

Corrected persistent MicroPython application, 190264 bytes:
`62802cbcd935b9fd152cac0a042ccde083790e62d3028b2c9b755f00f3907f8a`.

Corrected first stage, 14096 bytes:
`30ce46df29cee365d34d53eb97eccd869a4dd0bf9115ded7a4fb3ef7d7f271cf`.

Both come from `examples/micropython/multitouch`, environment `q343-flash`.
The application starts at 0x40000; filesystem 0x240000–0xFFFFFF is preserved.
Required early BOOT-button recovery remains in the first stage.

## Test fixture

[Preparation and hardware commands](../runtime-probes/micropython-mpy/README.md)
generate two source-free packages using pinned upstream mpy-cross with 31-bit
small integers. The native VM imports the nested package and exercises classes,
closures, comprehensions, a generator and exception handling successfully.

Hardware acceptance invokes the public `weirdo deploy --offline` command for
both versions, then imports after fresh raw resets. It checks no `.py` fallback
exists. Bad version, native architecture, integer width and magic headers must
fail before changing either package bytes or the device manifest. Saved user
files are compared before and after. Version 2 is retained temporarily for a
physical power-cycle check, then removed through an empty deployment.

The first installed diagnostic firmware enabled `.mpy` loading but still had
the incorrect QSTR. It is not the qualified final artifact. Its boot/program logs
are retained alongside the corrected results rather than counted as acceptance.

## Completed acceptance

- `cargo test -p weirdo --locked`: 4 library tests and 61 binary tests passed;
  hardware tests remain explicitly ignored by default.
- Clippy with warnings denied and formatting checks passed.
- `check-foreign-runtimes.sh` passed target linking/image checks and the new
  generated `/lib` string assertion.
- `check-foreign-projects.sh` passed relocated Q343/custom D121BBV projects,
  all four runtimes, RAM/NOR stages and identity refusals. This is build-only
  coverage for the synthetic second board.
- Native upstream MicroPython executed the nested bytecode fixture.
- [Corrected flash](q343-mpy-corrected-flash-final-2026-10-31.log) programmed and
  read-back verified the application and first stage, preserving the filesystem.
  Earlier two corrected-image attempts failed before the ROM handshake and
  performed no writes.
- [Corrected startup](q343-mpy-corrected-startup-2026-10-31.log) passed console,
  deliberate serial break, GC, input, repeated soft resets, display/touch owner
  checks and saved-file verification.
- [Reconnect stress](q343-mpy-reconnect-stress-2026-10-31.log) passed eight
  consecutive raw-reset/import/GC cycles after adding the connection settle delay.
- [Full bytecode acceptance](q343-mpy-compatibility-final-2026-10-31.log) passed
  install/update/import, all four invalid-header refusals, unchanged-manifest and
  bytecode comparisons, and saved-file preservation. Expected CLI errors in this
  log are the negative compatibility cases, each followed by a passing assertion.
- [BOOT recovery](q343-mpy-recovery-2026-10-31.log) entered the ROM and answered
  the read-only query, boot stage 0. No flash writes were performed.
- [Power-retention import](q343-mpy-power-retention-2026-10-31.log) verified the
  stored v2 package and saved file after USB removal/reconnection plus a manual
  RESET. The USB bridge reappeared as `/dev/cu.usbserial-10` rather than `-110`;
  the original fixed-port capture could not follow that move. This first attempt
  does not establish automatic cold startup.

The installed native CLI includes the corrected bundled runtime and 200 ms REPL
connection settle delay. Release executable SHA-256:
`2680e4492f92b2ea31d4b8b5a415e052b758618fe20a21b1169a77c1a806c66d`.

## Interrupted cold-start attempt

The owner reported "Does not start" after disconnecting the board end of USB
and reconnecting without RESET or BOOT. The
[capture](q343-mpy-final-cold-boot-2026-10-31.log) contains two sequences of
`NOR VERIFIED; EXEC`, `PSRAM RUNTIME OK`, and `PSRAM ADOPT OK`. The capture
process reported broken pipes and ultimately "USB serial connection did not
become usable". A subsequent `weirdo ports` and macOS USB registry inspection
showed no board USB bridge at all.

This is not an automatic cold-start pass. The markers establish progress into
the application, but not VM/demo readiness. They also do not establish why the
USB bridge disappeared or whether power remained stable. A different known-good
data cable connected directly to the Mac is the next check before changing
firmware. The v2 bytecode probe remains installed for the eventual cold-start
import check; cleanup and final REPL verification remain pending.

## Cold startup with replacement cable

With a different known-good USB data cable directly connected to the Mac, the
owner reported "Starts and touch works" without pressing RESET or BOOT. The
bridge appeared at `/dev/cu.usbserial-110`. The subsequent
[cold import check](q343-mpy-final-cold-import-2026-10-31.log) passed: the stored
v2 bytecode package imported and returned 42, no source fallback existed, and
the saved validation file matched. This check interrupts into the raw REPL and
then requests a friendly restart. Automatic startup/touch evidence comes from
the owner's observation before that interruption; no UART startup capture was
active for the replacement-cable attempt.

This establishes automatic cold startup and bytecode retention with the
replacement cable. It does not identify the electrical cause of the earlier
USB disconnects. No firmware changes or flash writes were made between the
failed observation and the successful replacement-cable check.

## Cleanup transaction recovery

The first [empty deployment](q343-mpy-cleanup-2026-10-31.log) timed out reading
a raw REPL response after connecting and querying the VM. The USB bridge
remained present. The CLI left the application stopped as designed.
The explicit [recovery command](q343-mpy-cleanup-recovery-2026-10-31.log)
reconnected without a hardware reset and reported that it recovered the previous
deployment transaction. The cause of this timeout is not established. This is
hardware evidence for recovering this interrupted cleanup, not a test of a
physical power cut during deployment.

The [cleanup retry](q343-mpy-cleanup-retry-2026-10-31.log) succeeded and verified
removal of the two managed bytecode files, then requested a friendly soft reset.
The managed compatibility `/boot.py` and package manifest remain. Empty package
directories may remain because deployment owns module files, not directory trees.

The [final REPL/storage check](q343-mpy-final-repl-2026-10-31.log) passed
interrupt, input, GC, raw REPL, deliberate serial break, repeated soft reset,
display/touch ownership and saved validation-file comparison. It requested the
touch demo's restart and released the serial port. The earlier complete bytecode
acceptance also compared `/finalizer.txt` before and after deployment.

Final formatting and whitespace checks passed. The installed `weirdo` still
matches the release executable byte-for-byte. No firmware code changed during
the replacement-cable and cleanup checks.

## Runtime impact

| Board/part and boot mode | Rust | Embassy | Arduino | MicroPython | Weirdo/templates | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| Q343/D121BAV, persistent NOR | Not affected | Not affected | Build-only regression | Hardware-passed portable bytecode install/update, invalid-header refusals, saved-file preservation, reset and cold-start import | Installed native CLI and corrected bundled SDK tested; no template change | Required first-stage hook unchanged; final-image BOOT query passed; normal cold startup observed with replacement cable |
| Q343/D121BAV, RAM | Not affected | Not affected | Build-only regression | Build-only for this bytecode change | Foreign runtime/project checks passed | Existing RAM upload path unchanged |
| Synthetic D121BBV custom board | Build-only regression | Build-only regression | Build-only regression | Build-only regression; no physical board | Relocated custom-project checks passed | Generated recovery requirements retained; hardware qualification unavailable |

## Limits

Support is for portable format-6 bytecode with up to 31-bit small integers.
Native/Viper and other architecture-specific `.mpy` files are refused. Firmware
freezing still consumes source `.py` files; deployment does not automatically
compile source to bytecode. Physical power cuts during an active deployment
remain unqualified. The cleanup timeout above remains unexplained, although
explicit recovery and the subsequent removal succeeded.

Arduino IDE packaging and native project import/export were deliberately left
outside this task.
