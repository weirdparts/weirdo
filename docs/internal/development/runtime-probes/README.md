# Foreign runtime build and handoff probes

## MicroPython console acceptance

`repl-check.rs` exercises the actual VM over serial. It interrupts the running
demo, checks recovery from a serial break, evaluation and GC, interrupts pure Python and standard sleeps,
checks ordinary buffered input and a changed interrupt character, exercises raw
REPL and raw soft reset, then repeats friendly soft reset three times. It leaves
the board at `>>>`. It never uploads firmware or writes flash.

Connection and post-break synchronization use upstream mpremote's CR/Ctrl-C
sequence, with a 200 ms settling interval after opening or clearing break.
The Q343 capture observed a damaged first byte after cold startup and after a
deliberate break; the VM must continue accepting subsequent input. Tests during
normal Python loops and sleeps still send a single Ctrl-C. Run full acceptance
with optional startup tracing disabled, since trace text interrupts raw-REPL
protocol responses.

```sh
cargo build --locked --manifest-path docs/internal/development/loader/Cargo.toml --bin weird-repl-check
docs/internal/development/loader/target/debug/weird-repl-check \
  --port /dev/cu.usbserial-110 --log /tmp/q343-repl.log
```

Close other serial monitors first. Add `--wait-boot` before tapping RESET without
BOOT to capture and verify the persistent loader's startup too. The probe uses
bounded timeouts and refuses to overwrite a capture. A passing build does not
establish a hardware pass; keep the transcript and exact firmware digest in the
validation record. Native calls finish before exceptions are raised, preserving
Rust borrows and scanout ownership. Test BOOT recovery independently because it
runs before the VM exists.

For a cold-start capture, build the `weird-power-capture` binary from the same
internal manifest and run it with `--port PORT --log NEW_LOG`. It waits for USB
removal and reconnection, then records for 30 seconds without transmitting data.
It shares Weirdo's DTR/RTS-preserving opener and releases the port when finished. Close other serial
tools before starting it. USB enumeration may miss the earliest boot messages.

To locate startup stalls, build a foreign project with `WEIRD_STARTUP_TRACE=1`
and `WEIRDO_SDK` pointing at this checkout. This enables bounded UART checkpoints
in the shared D121 runtime and a VM-ready marker in MicroPython. Ordinary builds
omit these optional checkpoints. Flash the explicit built `.wapp` path to avoid
rebuilding without the trace flag, and record its digest separately from normal
firmware. Trace output changes startup timing; repeat acceptance without it
after fixing the cause.

The trace also reports console poll, received-byte, receive-error and interrupt
counters once per second, alongside a non-consuming UART register snapshot.
Those prints occur after ABI calls return and do not raise VM events. They may
interleave with ordinary stdout, so they are for fault isolation only.

## Native device-object checks

`sh scripts/check-micropython-devices.sh` builds the actual `weird` native module
into upstream MicroPython's Unix port and links the real Rust ABI with its
explicit host fixture. The fixture installs two displays and two touch devices.
It tests device identity, selection, wrong-type calls, GC roots, deinitialization,
reopening and stale handles after simulated runtime teardown. It does not test
physical display scanout or replace the firmware's soft-reset acceptance run.
GC and Unix thread support are enabled for this host VM; the target port remains
single-threaded. The pinned Unix port's macOS realtime helper requires its
pthread declarations even though the test starts no Python threads.

## Runtime builds

The [Arduino filesystem probe](arduino-filesystem/README.md) tests the existing
LittleFS volume through File/FS without formatting it or replacing firmware.
Run `scripts/check-micropython-devices.sh` followed by
`scripts/check-arduino-filesystem.sh` for host ownership checks and volume
interchange before using the board probe.

Internal development tests, not installed SDK runtimes or user examples. Build
from the repository root:

```sh
NEWLIB_INCLUDE=/path/to/riscv-newlib/include \
  sh scripts/check-foreign-runtimes.sh
```

Requires the repository's Rust target/toolchain, Clang with a RISC-V backend,
LLVM binutils, target newlib headers, GNU Make and Python 3. Set `FFI_LLVM_BIN`
to the LLVM bin directory if it is not on PATH. Homebrew LLVM 22 is detected on
macOS. Apple Clang does not provide the required backend. Python runs upstream
MicroPython's build generators and the multitouch host regression test; upload
still uses the Rust CLI.

`NEWLIB_INCLUDE` must contain target C headers, not the host SDK. Only headers
are used. No newlib binary is linked. The pinned MicroPython `string0.c` supplies
the small libc routines for both probes, compiled as RV32IMAC/ILP32. MicroPython
also uses its own `printf.c`. No allocator, string library or VM is reimplemented.
Builtins remain enabled in VM translation units so its generated constant string
comparisons fold at compile time; the libc implementation disables builtins to
avoid recursive compiler-generated calls.

The script downloads missing sources into ignored `reference-downloads/runtimes`
and verifies clean checkouts at these commits. `WEIRD_RUNTIME_SOURCES` can select
another directory. It does not modify an existing checkout to match a pin.

| Source | Tag | Commit | License |
| --- | --- | --- | --- |
| ArduinoCore-API | 1.5.2 | `cd91833d90b4fe50e428021ba5051e2b7ceafc84` | LGPL-2.1-or-later |
| MicroPython | v1.29.0 | `0fd6c573ea815774668bbb16b8e197c8822368b2` | MIT |

Upstream source files and their license notices stay in those checkouts. LLVM
objects, Rust archives, ELF/map files, tool versions and sizes are retained under
`target/runtime-probes`. These artifacts are not release packages. Any future
distribution must include the applicable notices and LGPL source/relinking
materials. See the source repositories for the exact license terms.

## Arduino printing

For cross-board build coverage, `scripts/check-foreign-projects.sh` also uses
`boards/d121bbv-uart2.toml`. It is a synthetic, headless development fixture,
not a PCB profile. See the [portability record](../validation/board-portability-2026-10-31.md)
for its changed capabilities and qualification boundaries.

`arduino-print.cpp` derives from upstream `arduino::Print` and sends text and
integer output through the Rust C ABI. It links against the existing Rust
startup/archive with the real Q343 SRAM linker. It does not implement
`HardwareSerial`, sketch preprocessing, a Wiring core, `String` allocation,
Wire/SPI or Arduino platform packaging. Its size is a small integration example,
not a budget for all Arduino libraries.

The script verifies that Weirdo accepts its SRAM image before failing to open a
directory deliberately supplied as the serial port. It also links a separate
PSRAM application with the checked loader's startup archive. It never opens hardware.

## MicroPython builds

The minimal port compiles upstream's real bytecode compiler, VM, friendly REPL
and GC, including the `gc` module for acceptance tests. It uses the upstream RV32 NLR implementation, register/stack GC helpers,
readline, formatting and libc. Console and ticks call the existing Rust ABI.
The measurement profile omits the board's filesystem, `machine` module and
display adapters. All profiles use upstream arbitrary-precision integers;
floating point and native/Viper emitters are disabled. Raw/friendly mode changes preserve the current VM. Ctrl-D
at an empty prompt sweeps and deinitializes it, then starts a fresh VM. The
Rust-owned console remains installed across soft resets, while its foreign handle
is renewed. The measurement-only profile does not install display or touch.
The complete projects install the board module and its device objects. Their
handles are revoked during VM teardown, and their cached Python roots are cleared
before the next heap initialization. Ctrl-C uses upstream VM/event hooks.
Successful linking is not evidence of correct VM execution.

The measurement reserves a 64 KiB GC heap and 16 KiB stack. It deliberately links
at `0x50000000`, outside the supported boot layout, using `measurement.x`.
**Do not upload this ELF.** The script checks that Weirdo rejects it before the
hardware connection stage. Production linker limits and image validation are
unchanged. This is an estimate for loader planning, not a PSRAM boot image.

A separate `micropython/psram.elf` uses the checked application linker, 64 KiB
GC heap in BSS and 16 KiB stack. The script packages it as `micropython/psram.wapp`
and packages `arduino-psram.elf` as `arduino-psram.wapp`. Both envelopes use the
resolved Q343 identity from `target/loader-proof/board.toml`. ELF validation
checks memory bounds and rejects AMO/LR/SC instructions in both linked images.
No changes are made to the normal SRAM image limits or public runtime selection.

## CH32X035 MicroPython size

`ch32-micropython-size/` is a size-only build of upstream `ports/minimal` for
RV32IMC with the pinned zig clang, rust-lld and newlib headers. It links at the
CH32X035 addresses with an oversized FLASH region and no startup code, so an
overflow is measured rather than fatal. **Never program these ELFs.** The stub
console writes to a fake register so the I/O is not optimized away. The script
takes a toolchain root holding `zig`, `rust`, `newlib`, `micropython`, `bin/make`
and `python/bin/python3` (the 2026.11.02 release keeps Python in Weirdo's
content store, so link it in beside the others):

```sh
sh docs/internal/development/runtime-probes/ch32-micropython-size/measure.sh \
  TOOLCHAIN_ROOT target/ch32-micropython-size [save-restore.o]
ROWS="repl-port-floor host-compiled-repl" sh .../measure.sh TOOLCHAIN_ROOT target/ch32-micropython-size
```

Each row is one lever, then the combined smallest builds: `repl-port-floor`
(compiler, REPL and Ctrl-C), `host-compiled-repl`/`host-compiled-core` (no
compiler; `main.c` executes length-prefixed `.mpy` input) and the upstream
feature levels. `-msave-restore` rows link the bundled `save-restore.S` unless
another object is given. Every row is rebuilt from a clean directory. Do not
add `-ffreestanding` or `-fno-builtin` to the shared flags: ROM text compression
relies on clang folding `strcmp` against constant strings, and without builtins
`py/runtime.o` grows from 6 KB to 92 KB.

`console.sh TOOLCHAIN_ROOT OUT_DIR` sizes the two console candidates:
`console-rust/` (board init and weird-hal's usb-device CDC console with
1200-baud ROM entry behind a two-function C ABI, panics halting) and
`console-c/` (a hand-written CDC-ACM prototype with startup and SysTick, never
run). Results are in the
[CH32X035 MicroPython feasibility record](../validation/ch32x035-micropython-feasibility-2026-11-11.md);
earlier lever results are in the
[CH32X035 SDK record](../validation/ch32x035-sdk-support-2026-11-05.md#15-micropython-size-levers-and-flash-budget).

## Runtime hardware procedure

Build with the command above. Upload the SRAM first stage using the
[loader procedure](../loader/README.md), then attach from the repository root:

```sh
docs/internal/development/loader/target/debug/weird-loader-dev \
  --config target/loader-proof/board.toml \
  upload target/runtime-probes/arduino-psram.wapp \
  --port /dev/cu.usbserial-110 --seconds 15 --log /tmp/q343-arduino-psram.log
```

Expect the PSRAM entry/runtime/adoption messages, followed by
`ArduinoCore-API Print over Rust: 0` and increasing counters. This exercises
upstream `Print` formatting and its Rust-backed console, not a complete Arduino
core or sketch environment.
The [Q343 run](../validation/foreign-runtime-psram-2026-10-28.md) passed PSRAM
startup/adoption and printed counters 0 through 15 in order.

After another manual BOOT/RESET, upload the first stage again. Then send
`target/runtime-probes/micropython/psram.wapp` with the same command and a new
log path. Expect the startup/adoption messages and MicroPython's `>>>` prompt.
Open `weirdo monitor` from a Q343 project in an interactive terminal. Ctrl-A
enters raw REPL. Paste [acceptance.py](micropython/acceptance.py), then Ctrl-D
executes it. Expect `WEIRD_MICROPYTHON_PASS` and no exception output. At the empty
raw prompt, Ctrl-D soft-resets the VM. Repeat the script to check reset isolation.
Ctrl-B returns to the friendly REPL; Ctrl-] exits Weirdo.

The script checks arithmetic, containers, local GC roots, repeated allocation,
exception unwinding, allocation failure/recovery and globals after soft reset.
It runs on the board; it does not use host Python for serial communication.
The existing Weirdo terminal supplies all interactive transport. Capture raw
output and record results before treating either runtime as hardware-qualified.

## Compiled PSRAM program

`psram-app.c` links separately at `0x40010000`. The script embeds its flat image
into the private `psram-app` SRAM diagnostic and checks the combined build with
Weirdo and Clippy. No arbitrary executable format is accepted by this diagnostic.

The Rust diagnostic initializes PSRAM once, consumes the controller into owned
regions, then reserves 64 KiB for the image and 32 KiB for its stack. It zeros the
image region, copies the initialized bytes and fences instruction fetch. Small
assembly bridges switch and restore `sp` and `gp`, including restoring SRAM's
`gp` around callbacks. The C program checks initialized globals, BSS persistence,
read-only data, a 1 KiB stack array, and a Rust callback using the PSRAM stack.
After 32 calls, the Rust caller checks stack guard bytes and callback count.

After building, remove any recovery SD card and enter ROM download mode with
BOOT/RESET. From `docs/internal/development/firmware/d121`:

```sh
weirdo --env psram-app run \
  target/weirdo/psram-app/riscv32imac-unknown-none-elf/release/d121bav-psram-app.aic \
  --initiate --seconds 20 --no-input
```

Pass the prebuilt AIC as shown. Rebuilding this diagnostic requires the
`WEIRD_PSRAM_PROBE` absolute path set by the check script. Expected output is
`PSRAM APP PASS calls=32 callbacks=32 data/bss/rodata/stack/guards=ok`.
The image asserts caches and machine interrupts are disabled. It writes no flash.
The [Q343 hardware run](../validation/foreign-runtime-builds-2026-10-28.md)
passed all 32 calls and callbacks with intact stack guards.

This tests a returning foreign call with retained Rust owners. It is not a
general loader or a new public boot ABI. Application identity/integrity,
partitioned flash loading, interrupts, cached execution and recovery remain
separate work. The [checked loader](../loader/README.md) supplies the separately
tested non-returning handoff and PSRAM startup adoption.

## Runtime expansion probes

The [runtime expansion record](../validation/runtime-expansion-2026-10-31.md)
tracks physical acceptance separately from software checks.

- `arduino-libraries/` builds pinned Adafruit GFX and CRC32 with owned display
  and touch adapters.
- `micropython-libraries/` uses pinned micropython-lib defaultdict/operator,
  upstream framebuf, touch input and LittleFS.
- `watchdog/` feeds a watchdog, then deliberately allows expiry from RAM.
- `arduino-reset/` calls the public Arduino reset API from RAM and checks return
  to installed firmware. Never flash this probe persistently.
- `arduino-watchdog-clock/` checks watchdog thresholds and the counter rate
  against the monotonic timer, then deliberately lets it expire. Run only in RAM.
- `debug-fault/` deliberately traps from RAM for `monitor --elf` acceptance.
- `scripts/check-symbols.sh` tests source lookup against a real RV32 DWARF ELF
  without connecting hardware.

The ignored Weirdo tests `hardware_deployment_soak`, `hardware_gc_timing` and
`hardware_application_files` require `WEIRDO_TEST_PORT`. Run them sequentially,
with other monitors closed. The soak preserves the existing package set and
saved-file sentinels; the file test refuses pre-existing probe paths or main.py.
They interrupt and restart the installed application. The default soak has 30
rounds; `WEIRDO_SOAK_ROUNDS` can select a different bounded run. Set
`WEIRDO_TRACE_DEPLOY=1` to retain operation/phase timings in the capture.

On the updated persistent MicroPython image, `hardware_graphics_timers` checks
framebuf copies, timer ownership and VM-reset cancellation.
`hardware_reset_services` deliberately resets the chip through `machine.reset()`
and then lets a watchdog expire across a VM reset. It verifies normal NOR startup,
the watchdog reset flag and saved-file sentinels. It requires a working installed
application; do not run it against an unqualified persistent boot path.

`hardware_upstream_libraries` resolves the pinned `micropython-libraries/` lock
offline, adds its modules without replacing existing packages, and prompts for
30 seconds of physical touch. It exercises display drawing and a LittleFS file
roundtrip, then restores the original package set and checks saved files. It
refuses existing probe/library paths. If it fails after deployment, inspect the
retained files and journal before cleanup; it does not hide failures with an
automatic retry. These tests use the same `WEIRDO_TEST_PORT` and must run alone.

## PIOC Rust programs

`ch32-pioc-rust` runs a `#[pioc::program]` module on a ch32-pico with no
wiring: the PIOC drives PC7, an unconnected pad while SJ1 is open, and the
host reads it back from GPIOC INDR. Opening the USB console (or sending `t`)
runs eleven checks: static initialization, byte arithmetic and a called
function over 64 operand pairs, `u16` arithmetic through shared variables,
pin drive read back by the PIOC and the host, `delay_ms(100)` and a run-time
`delay_us(20000)` timed by SysTick, a 9979.2 Hz square wave counted from
INDR, array reads with a variable index, the command count, and `IO0.set`
through `BP1F` at both levels. Lines are
`<id> ok|FAIL <value>`, then `PASSED` or `FAILED <n>`.

```sh
cd docs/internal/development/runtime-probes/ch32-pioc-rust
weirdo build
weirdo --port /dev/cu.usbmodemSERIAL flash --initiate
weirdo --port /dev/cu.usbmodemSERIAL monitor --seconds 5 --no-input
```
