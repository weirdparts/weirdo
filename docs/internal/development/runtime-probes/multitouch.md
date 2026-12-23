# Multitouch runtime example checks

The actual user sources live in `examples/arduino/multitouch/` and
`examples/micropython/multitouch/`. The C++ header and native MicroPython module
live in `runtimes/`. Shared startup and board setup live in `runtimes/d121`.

## Build

From the repository root:

```sh
sh scripts/check-multitouch-runtimes.sh
```

The script needs the repository Rust toolchain, a host C++ compiler and Python 3
for the rendering regressions. Project builds install their pinned compilers,
newlib headers and runtime sources through Weirdo. `NEWLIB_INCLUDE` and
`FFI_LLVM_BIN` are not required for those managed builds. The separate
[runtime size probes](README.md#runtime-builds) retain their explicit-tool workflow.

The script invokes `weirdo build` in each complete project. Weirdo compiles
`src/main.cpp` with the shared setup/loop entry or freezes `src/main.py` into
the MicroPython runtime. Both use the same Rust bootstrap and image validator.
The separate Print and minimal REPL probes remain in `check-foreign-runtimes.sh`.

Each project writes `target/weirdo/q343/application.wapp`, its ELF and resolved
board configuration inside its own directory. `check-foreign-projects.sh`
additionally builds copies outside the repository, with spaces in their paths,
checks both upload stages before a deliberately invalid port, and verifies
persistent partitions, library resolution and refusal of unsupported configurations.

`scripts/check-multitouch-examples.sh` runs the actual sketch and Python source
against host display models. It checks both alternating buffers against full
redraws through overlaps, edges, releases and missing reports, and limits each
update to 6,250 requested pixel writes. The Python test uses the host reference
interpreter; it does not qualify the embedded VM. This check also runs in CI.

`scripts/check-micropython-devices.sh` additionally runs the native device module
in the pinned upstream Unix MicroPython VM, with two independent displays and
touch controllers provided by the Rust ABI fixture. See the
[device API record](../validation/device-objects-2026-10-29.md) for lifetime,
GC, invalidation and target hardware status.

The linker keeps code, statics, VM heap and stack outside the adopted free-memory
tail. Board startup splits two framebuffers from that tail and retains unused
memory separately. It initializes the existing GT911 driver and scanout, then
transfers their owners into the FFI platform. Reset/IRQ pads remain owned by the
adapter; startup retains the backlight. No PSRAM retraining occurs in the app.
The optional internal `ui-benchmark` feature prints one `UI BENCH` line,
measuring a full clear, two marker fills and a display swap in microseconds.
Its writes use the same C ABI as the examples. Both examples initialize their
two buffers afterward; the measurement does not affect their marker histories.
Normal Weirdo builds omit this measurement feature.

## Upload and observe

Remove recovery SD and enter ROM mode with BOOT/RESET, then run from the chosen
example directory:

```sh
weirdo --port /dev/cu.usbserial-110 run --initiate --seconds 20 --no-input \
  --log /tmp/q343-multitouch.log
```

Use the actual port and a different log for each run. Repeat BOOT/RESET before
switching runtime. Weirdo builds and validates both stages before opening the
port. Flash is unchanged. The [Arduino](../../../reference/arduino.md) and
[MicroPython](../../../reference/micropython.md) guides
contain the project configuration and tool prerequisites.

Expect a blue screen. Touch and drag near all corners, overlap multiple fingers,
lift one while retaining the others, then release all. Each active finger should
have a colored square, colors should follow IDs, and release should leave no
trails. Record the number of contacts physically observed and each language's
result separately. UART entry/adoption messages and transfer verification do not
prove panel output or correct touch behavior.

## Recovery and support limits

D121 persistent Rust/C ABI startup already generates the early software BOOT
hook from board configuration and rejects missing recovery configuration/image
markers. The PSRAM runner now explicitly refuses a persistent environment at
compile time. Its diagnostic pre-init hook is also excluded from a build marked
as requiring recovery. `check-ffi.sh` verifies both runner configurations in CI.

Persistent Arduino and MicroPython projects use a separate NOR first stage.
It checks BOOT before external-memory setup or second-stage execution, including
with a missing or invalid application. The PSRAM application cannot replace
this first stage. See the [runtime requirements](../runtime-support.md) and
[persistent loader record](../validation/foreign-persistent-2026-10-28.md).

Both examples use per-buffer marker history as the Rust example does. They
still have blocking I2C/presentation and execute from uncached PSRAM. Cached execution,
and other physical board profiles remain separate work. GPIO interrupt execution
from PSRAM has subsequent Q343 coverage in the
[runtime parity record](../validation/runtime-parity-2026-10-31.md). The
[initial multitouch record](../validation/multitouch-runtimes-2026-10-28.md),
[persistent console record](../validation/micropython-console-persistent-2026-10-28.md)
and [device API record](../validation/device-objects-2026-10-29.md) distinguish
hardware results by artifact. MicroPython's console record covers Ctrl-C,
soft reset and cold boot for the earlier ABI 2 image.
