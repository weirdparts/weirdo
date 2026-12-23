# Runtime peripheral parity and deployment reliability

This record tracks the follow-up on the existing JC4827Q343 / D121BAV.
No second board, external jumper wiring or measurement equipment is available.
Arduino IDE packaging and native project import/export remain deferred.

## Implemented contracts

- MicroPython hardware SPI, ADC, PWM and deferred edge-triggered Pin IRQs reuse
  the shared Rust owners. I2C adds scan, empty address probes, held transactions,
  explicit cancellation and clock changes. ABI 6 adds PWM frequency query/update.
- IRQ delivery uses upstream MicroPython's IRQ object and scheduler. The Rust
  callback records a pending slot; Python runs later, after Rust returns.
  Active registrations root their pins/handlers, and detach/reset invalidate
  queued delivery. Full scheduler queues retain notification for another poll.
- The shared foreign runtime enables interrupts after installing its peripheral
  registry. Required early BOOT recovery remains in the first-stage loader.
- Upstream MPZ supplies arbitrary-precision integers. This also allows normal
  frozen constants such as `(100000, 400000)` without a special source rewrite.
  The RV32 port defines its signed machine-integer limit without POSIX headers.
- Raw-paste advertises a smaller input window than the polled UART capacity.
  The old upstream default described 256 bytes, but the software ring has only
  255 usable slots and parsing/GC can delay polling. This corrects a buffering
  contract; it is not proof of the earlier deployment timeout's cause.
- `WEIRDO_TRACE_DEPLOY=1` prints operation names, paths and elapsed times without
  source/file contents. Errors identify the failed filesystem operation and
  raw-REPL response phase. The response timeout remains 15 seconds.

## Baseline hardware evidence

These tests used the previously installed ABI 5 firmware, before updating any
firmware for this work. Its package deployment result must not be attributed to
the new raw-paste configuration.

- [Raw-paste stress](q343-raw-paste-baseline-2026-10-31.log): 36 commands spanning
  payloads of 31–4096 bytes, byte-for-byte length/sum checks and GC, passed.
- [Deployment trace](q343-deploy-trace-baseline-2026-10-31.log): three complete
  install-v1/update-v2/remove cycles passed through the native CLI. All 660 traced
  filesystem commands succeeded; the longest took 3550 ms. No reset was needed.
  The managed package set ended empty, retaining the compatibility bootstrap.

The previous cleanup timeout remains unexplained. These results establish that
it does not reproduce on every transaction. Do not report it as fixed without
additional evidence.

## Software checks

The native upstream VM checks cover the new adapters, ownership, GC/finalizers,
deferred IRQ dispatch, stale queued registrations, scheduler saturation,
LittleFS, portable bytecode import and arbitrary-precision arithmetic. They pass.
The target peripheral probe and persistent MicroPython application build and
pass image validation, including the uncached-PSRAM instruction audit.
The workspace check, [C ABI check](ffi-parity-check-2026-10-31.log),
[CLI tests/Clippy](weirdo-parity-check-2026-10-31.log),
[dependency audit](parity-dependencies-2026-10-31.log) and runtime link probes
pass. The [native MicroPython tests](micropython-parity-native-2026-10-31.log)
exercise the actual upstream VM. The relocated Q343/custom D121BBV matrix passes
all four runtimes and RAM/NOR image refusals, including a final run with the
Cargo path fix below.

Fresh-build comparisons initially failed because Cargo used the random temporary
SDK symlink in path-package identities. Rust source remapping alone did not
remove those identity differences. Cargo now uses the stable canonical SDK
manifest; native Make retains the alias required for paths containing spaces.
Two fresh Arduino builds and two fresh MicroPython builds now produce identical
application bytes. Rust/C source prefixes and the MicroPython build date are
normalized. This establishes same-host application reproducibility, not
cross-host equivalence or reproducibility of every intermediate/debug artifact.

The final comparison's persistent MicroPython artifacts are:

- `application.wapp`: SHA-256 `45f5ccf1c08082ea722695a3dd2282da65c14388ec5331ba6237bcd4944ab6cf`.
- `d121bav-nor-loader.aic`: SHA-256 `7bf8d4d077f318eea03eee4f5fca8e4cc090c7bbab43118ee5d75079473257f3`.

The peripheral RAM probe is SHA-256
`22d4ede0ec5e8efccbd0aa427a43e8e808faabee542d880ae642c4c89fb961b0`.
Installation and hardware acceptance of these artifacts are recorded separately.

## Hardware acceptance

The [RAM peripheral capture](q343-peripheral-probe-2026-10-31.log) passed:
GT911 scan/probe and held/combined reads at 100/400 kHz, eight ADC conversions,
PWM frequency/duty configuration, and 48 deferred GPIO callbacks with 16 touch
reports and a release. The owner did not notice backlight brightness changes;
physical PWM output remains unconfirmed. ADC values were uncalibrated floating
input counts, not an accuracy test. The probe returned to the friendly REPL.
The capture later contains a NOR startup banner; its reset trigger was not
recorded. Probe acceptance ends at `PERIPHERAL_PROBE_PASS`; final persistent
startup is covered independently below.

The [persistent flash](q343-parity-flash-2026-10-31.log) programmed and verified
the application and first stage above, preserving the filesystem. After the
owner reset without BOOT, the [console check](q343-parity-persistent-repl-2026-10-31.log)
passed startup, all new peripheral type imports, MPZ arithmetic, scheduled
callbacks, Ctrl-C, deliberate serial break, input, GC, raw REPL, repeated soft
reset, device ownership and the saved validation file. It restarted the demo.

The [ABI-6 raw-paste test](q343-raw-paste-abi6-2026-10-31.log) passed all 36
commands in 26.71 seconds. An immediate reconnect after its friendly reset
[timed out before any deployment operation](q343-parity-mpy-2026-10-31.log).
The restart marker precedes VM teardown/reinitialization, including clearing
the input ring and disabling the interrupt character during initialization.
One early Ctrl-C can therefore be lost. Connection setup now repeats only its
interrupt/mode-control sequence every 500 ms within the existing 15-second
deadline, observes a friendly prompt, then enters raw mode. It never retries
Python commands or filesystem mutations. A regression test drops the first
interrupt and checks successful synchronization; broken pipes are not retried.
The [full bytecode retry](q343-parity-mpy-retry-2026-10-31.log) passed install,
update, nested imports, exceptions, GC, invalid-header refusal and both saved
file comparisons in 173.21 seconds. Eight [immediate restart/reconnect cycles](q343-parity-reconnect-2026-10-31.log)
passed in 28.65 seconds, with no delay inserted after the restart marker.
This is a different phase
from the earlier cleanup timeout; its fix does not establish that timeout's cause.

The unpublished [peripheral project](../runtime-probes/micropython-peripherals/README.md)
uses the onboard GT911 and PE12 backlight, with display/touch adapters disabled.
It can establish I2C transfers, ADC conversion completion, visible PWM activity
and touch-triggered deferred GPIO delivery. It cannot establish ADC calibration,
PWM frequency accuracy or SPI electrical operation.

The ignored `hardware_deploy_recovery_prepare` test creates a durable, known
incomplete two-file update, then stops between completed operations. After a
physical power cycle, `hardware_deploy_recovery_verify` invokes public
`weirdo deploy --recover`, checks both restored files and the manifest, checks
saved user files, and removes its probes. This tests power loss between file
operations, not an interrupted NOR program/erase pulse.
Existing managed bytecode modules are preserved while these two extra test
modules are installed, updated and removed, allowing a cold-start import check
after recovery on the same power cycle.

The [preparation](q343-deploy-power-prepare-2026-10-31.log) established a mixed
v1/v2 state with a durable journal and no commit marker. The owner unplugged the
board for ten seconds and reconnected without BOOT or recovery SD, then confirmed
normal touch tracking. The [cold capture](q343-parity-cold-2026-10-31.log) observed
USB removal/reconnection and NOR verification/PSRAM adoption. Capture began after
the first startup banner; it does not claim to contain every power-on byte.

The [public CLI recovery](q343-deploy-power-recovery-2026-10-31.log) passed after
that power cycle, restoring both v1 files and their manifest hashes, confirming
idempotent recovery, preserving both saved files and the existing managed
bytecode package, then removing only its two extra modules. The [cold-start
bytecode check](q343-parity-mpy-cold-2026-10-31.log) imported version 2 and ran
its computation without a source fallback; the saved validation file matched.

The [final-image BOOT check](q343-parity-recovery-2026-10-31.log) returned D12x
ROM boot stage 0 after the owner held BOOT across RESET. No flash write was
performed by that check. Normal warm/cold startup, REPL/storage/bytecode checks,
touch behavior and BOOT recovery have now passed on the installed MicroPython
artifact. The [package cleanup](q343-parity-package-cleanup-2026-10-31.log)
removed the managed bytecode fixture successfully without a timeout; the
compatibility bootstrap remains.

The installed native CLI matches `target/release/weirdo` byte-for-byte:
SHA-256 `59cbc488f96fa478d5b16abff0df58959337854b725188cb822ad0a4b0a5efe2`.
Its reconnect fix does not require a firmware reflash.

The [Arduino onboard probe](../runtime-probes/arduino-peripherals/README.md),
SHA-256 `0f21d1bc6f4f641a5b26417e5639eeb1bc1bf7eb968d141eda034dae76f8bd5c`,
ran in RAM after that ROM query. Its [capture](q343-arduino-peripheral-probe-2026-10-31.log)
passed native Wire address probes and held/repeated-start reads at 100/400 kHz,
eight ADC conversions, PWM duty configuration, and 618 ISR callbacks alongside
282 touch reports and a release. The callback ran from PSRAM and only updated
a volatile counter. PWM waveform/brightness and ADC accuracy remain unqualified.
No persistent image or saved files were changed by the RAM test.

The owner reset without BOOT to return to the installed MicroPython image.
The [final console check](q343-parity-final-repl-2026-10-31.log) passed startup,
new type imports, MPZ/scheduler behavior, serial-break handling, input/GC/raw
REPL, repeated soft reset, device ownership and saved-file verification. It
requested the touch demo's restart and released the serial port. No deployment
transaction or temporary test module remains; the managed bootstrap is retained.

## Runtime impact

| Board/part and boot mode | Rust | Embassy | Arduino | MicroPython | Weirdo/templates | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| Q343/D121BAV, RAM | PWM API build/host checks | Shared HAL build checks | Hardware-passed Wire/ADC/IRQ probe; PWM configuration only | Hardware-passed I2C/ADC/IRQ probe; PWM configuration only | Bundled SDK checks and same-host application reproducibility passed | RAM upload does not replace persistent recovery |
| Q343/D121BAV, NOR | Existing application unchanged | Existing application unchanged | Build regression; prior persistent hardware evidence, no new Arduino flash | Hardware-passed startup, REPL, files, bytecode, power-cycle deployment recovery and touch | Baseline stress and updated-runtime deployment/cleanup passed; reconnect fix tested | Final-image normal warm/cold boot and BOOT-to-ROM passed |
| Synthetic D121BBV custom board | Build-only | Build-only | Build-only | Build-only | Relocation, both boot stages and identity-refusal matrix passed | Generated requirements retained; no physical qualification |

Electrical SPI/ADC/PWM qualification and a physical second board remain outside
what the current equipment can establish. Do not promote those rows to passed.
