# First-party Arduino and MicroPython plan

For implementation and subsequent changes, follow the
[runtime support checklist](runtime-support.md). It defines how shared changes
reach each runtime, how support is qualified and where required recovery lives.

This is the historical integration plan from 2026-10-28. Its proposed APIs and
pending milestones are retained as design history, not current instructions.
Project scaffolding, library management, RAM/persistent execution, device
objects, storage and REPL support have since been implemented. Use the
[support matrix](../../reference/support.md), user guides
([Arduino](../../reference/arduino.md),
[MicroPython](../../reference/micropython.md)) and
[D121 portability record](validation/board-portability-2026-10-31.md) for current
behavior and qualification limits.

## Original milestone snapshot

Status: runtime integration plan, 2026-10-28. Board/custom selection and both
Rust templates are implemented in `weirdo init`. The initial GPIO/console/time
C ABI has host conformance, mixed-language firmware link coverage and a passing
Q343 SRAM C++ startup/console/time test. Electrical GPIO and persistent boot
qualification remain pending. See the [C ABI probe](ffi/README.md) and
[validation record](validation/ffi-2026-10-28.md). The Arduino core,
MicroPython port remain planned. An internal PSRAM application loader has passed
its first C++/Rust hardware test. Upstream ArduinoCore-API `Print` also runs from
PSRAM over the Rust C ABI. The minimal MicroPython compiler/VM/GC/REPL passed
execution and soft-reset checks on Q343. Both multitouch examples build but
still need physical display/touch acceptance. Persistent PSRAM boot remains
unavailable until its first stage provides qualified BOOT recovery.
See the [runtime test record](validation/foreign-runtime-psram-2026-10-28.md).
The first hardware
target is JC4827Q343/D121BAV. Other boards require their own runtime qualification.
The multitouch directories now contain complete experimental `weird.toml`
projects. Weirdo dispatches their framework builds and two-stage RAM uploads
using bundled runtime sources. Copied-project tests cover both languages.
The [Arduino](../../reference/arduino.md) and
[MicroPython](../../reference/micropython.md) guides define the accepted subset;
general framework packages, foreign dependency management and persistent
loading remain outstanding.
See the [project initialization checks](validation/project-init-2026-10-28.md)
for the completed Rust scaffolding milestone.
The [project library plan](project-libraries.md) records the implemented Cargo
dependency commands and planned environment-scoped declarations for Arduino
and MicroPython.

## Shared Rust implementation

Keep peripheral implementations in weird-hal. Native Rust applications call its
typed APIs directly. Arduino and MicroPython call a shared, allocation-free
`weird-hal-ffi` static library through a small C ABI. C++ and C adapters provide
the conventions of their respective runtimes without duplicating registers,
clock setup, PSRAM training or peripheral drivers.

Proposed ownership:

- `crates/weird-hal-ffi/`: C ABI over the existing Rust HAL and portable device
  drivers. Compile one exact chip and resolved board configuration per archive.
- `runtimes/arduino/`: Arduino platform, core adapters, generated variants and
  package metadata. Reuse upstream ArduinoCore-API.
- `runtimes/micropython/`: port and native adapters built with pinned upstream
  MicroPython sources. Keep downstream patches small and attributable.
- `examples/arduino/` and `examples/micropython/`: ordinary user applications.
- `crates/weird-board-config/`: shared board facts, validation and generated
  Rust/C configuration. Do not maintain separate handwritten pin catalogs.
- `crates/weirdo/`: project selection, build orchestration, artifact validation,
  upload and terminal. Development-only probes remain internal.

The FFI is an integration boundary, not a second HAL trait system. Add operations
when an adapter needs them. No whole-HAL binding generator or generic RPC layer
is needed. Architecture-specific bootstrap code may differ between ports while
the language adapters and portable peripheral APIs remain shared.

## Binding generation decision

Use Mozilla's [cbindgen](https://github.com/mozilla/cbindgen/blob/main/docs.md)
to generate C declarations from the Rust exports. Pin its version, generate a
deterministic header in maintainer builds, and check regeneration in CI. Ship the
header with its matching static library. Cbindgen generates declarations; we
still write and review the FFI implementations and language adapters.

Do not use UniFFI for the device boundary. Its
[supported bindings](https://mozilla.github.io/uniffi-rs/) target Kotlin, Swift
and Python, with Ruby and third-party integrations also documented. Its
[Python library template](https://github.com/mozilla/uniffi-rs/blob/main/uniffi_bindgen/src/bindings/python/templates/NamespaceLibraryTemplate.py)
uses `ctypes` and loads a shared library. That is not a MicroPython native module.
Its current [Rust call support](https://github.com/mozilla/uniffi-rs/blob/main/uniffi_core/src/ffi/rustcalls.rs)
also uses `std` and panic catching. Adapting it to our bare-metal C++/MicroPython
boundary would add a binding backend and runtime work rather than remove it.
UniFFI remains a possible tool for a future desktop API around Weirdo.

Generate board tables, capabilities, headers and repetitive build metadata.
Handwrite the adapters that define `Wire` transactions, Python exceptions, GC
roots and release semantics. A generated signature cannot determine those
contracts. Avoid introducing another interface-description language at this stage.

## FFI contracts

Start with GPIO, monotonic time/delay, UART and blocking I2C/SPI operations backed
by implemented hardware. Add display/touch after validating the base boundary.
Do not turn a blocking call into a hidden Embassy executor.

Use fixed-width status values and `repr(C)` records, with integer tags validated
before conversion into Rust enums. Buffers use pointer/length pairs. Define null
handling, alignment, permitted aliasing, partial transfers and timeout units.
Pointer checks cannot establish that arbitrary C memory is valid; document caller
requirements on every unsafe export. Do not expose Rust references, trait
objects, futures, `Vec`, `String` or Rust enum layouts.

Store concrete Rust peripheral owners in bounded storage behind checked handles.
Use generations to reject stale handles and reject conflicting pin/peripheral
claims. No heap is required for handles. A resource used by the REPL or display
cannot also be independently acquired by an application adapter. Specify sharing
and reference ownership for bus wrappers that need it.

For the initial ABI, calls originate from one foreground execution context;
interrupts service HAL state but do not reenter exported operations. Keep global
critical sections short, never around an entire blocking transfer. Specify an
ABI version query and compatibility checks, plus C/C++ compile/link checks for
structure sizes and exported symbols.

Rust returns errors before adapters translate them. Rust panics terminate through
the selected firmware panic handler and never unwind across C. MicroPython's
non-local exception mechanism must never jump across a live Rust frame. Do not
call allocating or exception-raising Python functions from Rust callbacks. Rust
records events; C drains them and invokes the VM after returning from Rust.
See MicroPython's [NLR definitions](https://github.com/micropython/micropython/blob/master/py/nlr.h).

Blocking transfers borrow caller storage only until return. Long operations
needed by an event loop can later expose bounded start/poll/cancel operations
with explicit ownership, not foreign Rust futures. Cancellation completes only
after hardware stops accessing the buffer.

## Startup and scheduling

Reuse the existing chip bootstrap and BOOT recovery logic. Each firmware links
exactly one reset path, trap dispatcher, critical-section implementation and
monotonic time owner. Split low-level startup from the application entry shim
where necessary; do not link a second vendor startup alongside it.

Rust templates use either a synchronous entry or Embassy's entry integration.
Arduino enters C++ initialization and then `setup()`/`loop()`. MicroPython enters
the C VM initialization and its event loop. Neither foreign port requires
Embassy. Each adapter must describe timer/interrupt ownership and event polling.

For mixed Rust/C/C++, pin matching ISA, endianness, calling convention and floating
point ABI. Start the D121 proof with RV32IMAC/ILP32 consistently, matching the
existing Rust target. Test data/BSS initialization, global pointer, stack
alignment, C++ constructor arrays, libc needs and panic behavior. Keep
cross-language LTO disabled initially; ordinary object linking is sufficient.

## D121 prerequisite: larger application images

The current [linker](../../../crates/weird-board-config/templates/link.x),
[image validation](../../../crates/weirdo/src/backends/image.rs) and flash flow
support small SRAM-executed applications. The linker exposes a `0x4f00`-byte region
after the image header, with a 4 KiB stack reserve in the examples. This is a
supported boot-layout limit, not a claim about all SRAM physically on the chip.
The touch demo already approaches that limit. We must not promise a MicroPython
VM or general Arduino application will fit there.

The [upstream build probes](validation/foreign-runtime-builds-2026-10-28.md)
measure 9,658 bytes for an Arduino `Print` application before its SRAM stack,
and 174,082 bytes for minimal MicroPython including a 64 KiB GC heap and 16 KiB
stack. These are build measurements, not qualified runtime ports. MicroPython
does require a larger execution path. The preferred candidate is an SRAM first stage that
initializes PSRAM and loads a checked application into a reserved PSRAM region.
The [bounded PSRAM execution test](validation/jc4827q343-psram-exec-2026-10-28.md)
passed 384 function calls on Q343 with caches disabled, including replacing
instructions at the same address. A subsequent
[compiled C program test](validation/foreign-runtime-builds-2026-10-28.md)
passed 32 calls with PSRAM globals/stack and callbacks into SRAM Rust code.
The [internal checked loader](loader/README.md) now builds a UART first stage,
shared image validator and non-returning PSRAM startup. Its software checks and
the corrected C++/Rust hardware run pass, including free-memory adoption and
repeated C ABI conformance output. The diagnostic run exposed a peripheral
ownership atomic instruction fault in uncached PSRAM. The HAL/C ABI guards now
use short critical sections; the linked probe is checked for AMO/LR/SC instructions.
Cached execution remains unvalidated.
A data-memory test alone does not
establish executable memory. Do not assume NOR XIP support as a shortcut.

The proof must cover:

1. SRAM-only PSRAM initialization, followed by copied code execution and return
   to an SRAM diagnostic. Establish instruction fencing/cache behavior.
2. Explicit regions for application code/data, VM or C heap, display buffers and
   stacks. Preserve training scratch and loader working memory until handoff.
3. A validated handoff that adopts initialized PSRAM without retraining or
   clearing live application code. The experimental `rt-psram` path keeps
   `SRAM_STARTUP` false and consumes the controller token to adopt only storage
   after the application stack. The C++/Rust hardware probe passed this path;
   future runtime layouts need equivalent ownership checks.
4. Versioned layout, bounds and integrity checks in host and first stage.
   Digests detect corruption; they are not secure-boot signatures.
5. Generated flash partitions for loader, application and filesystem, with no
   guessed offsets into factory data. Extend the flash agent's bounded writes
   and image identity checks; the current primary-slot writer is insufficient.
   An application update must not erase user scripts.
6. Early BOOT recovery independent of the VM, behavior for missing/corrupt apps,
   and an exercised recovery route before the first layout migration. Distinguish
   firmware replacement, filesystem provisioning and full restore.

Record power-on and warm-reset results for the exact image. Keep the SRAM path
for small Rust and C diagnostics. Larger images should also benefit Rust users.

## Arduino port

Reuse [ArduinoCore-API](https://github.com/arduino/ArduinoCore-API) for common
interfaces and implementations. Supply thin C++ implementations for GPIO, timing,
`HardwareSerial`, `Wire` and `SPI` over the C ABI. Preserve transaction, timeout
and return-value semantics. Pin numbers and aliases come from the resolved board.
Document or reject unsupported ADC/PWM/interrupt capabilities; do not silently
implement them as no-op functions.

A first-party release needs the official
[platform structure](https://docs.arduino.cc/arduino-cli/platform-specification/):
`platform.txt`, `boards.txt`, variants, tool recipes and Boards Manager packaging.
Use `arduino-cli` for sketch preprocessing, library discovery and compilation.
Do not implement another `.ino` compiler workflow in Weirdo. Upload recipes call
Weirdo's transport. Avoid recursive builds: a platform's Rust archive hook builds
that archive directly, without calling the outer `weirdo build` again.

Generate the variant and Rust archive from the same resolved configuration.
Custom boards receive project-local platform configuration. Cache keys include
board fingerprint, toolchain, HAL revision, ABI and compile options. Test ordinary
Arduino CLI and IDE workflows without requiring a Weirdo project directory,
as well as the Weirdo-managed workflow.

Keep display integration separate from basic Wiring compatibility. An adapter
can later target an established Arduino graphics API using bulk framebuffer
operations. Avoid one FFI call per pixel as the only rendering path.

## MicroPython port

Build a real port around upstream's
[porting interface](https://docs.micropython.org/en/latest/develop/porting.html).
Begin with the bytecode VM, UART REPL, time and `machine.Pin`, then UART/I2C/SPI
classes backed by the C ABI. Do not promise native/Viper emitters in the first
port. Reuse GC/register helpers after validating the architecture and compiler.
A native extension alone does not supply startup, a heap or REPL.

Reserve a PSRAM GC heap separate from executable code and display memory. Keep
Rust bookkeeping outside the GC heap. Any retained Python object must be rooted
explicitly. Soft reset must stop transfers, release VM-owned resources, invalidate
handles and clear roots before rebuilding the heap. It must not reinitialize
PSRAM while executing code or scanning out a framebuffer from it.

Reuse upstream VM, filesystem and rendering modules. Expose standard `machine`
interfaces; reserve a board/display module for features without a standard
equivalent. Use [framebuf](https://docs.micropython.org/en/latest/library/framebuf.html)
for drawing into Python-owned RGB565 storage. Initially copy completed frames
into Rust-owned scanout buffers. A persistent writable Python view must not
modify a buffer being displayed. Rooting alone does not prevent that mutation;
a future zero-copy API needs a stricter ownership design.

Use upstream filesystem code over a Rust-backed NOR block adapter and a declared
partition. Make formatting explicit. Qualify erase geometry, error propagation
and reset behavior before storing scripts. Test REPL Ctrl-C, soft reset, event
polling and Python `asyncio` responsiveness. Long HAL operations need bounded
polling so the VM can process events without a callback jumping through Rust.

Support friendly/raw REPL so existing tools remain interoperable. Weirdo can
implement the documented [raw-paste protocol](https://docs.micropython.org/en/latest/reference/repl.html)
in Rust to run scripts without host Python. Use
[mpremote](https://docs.micropython.org/en/latest/reference/mpremote.html) as an
interoperability reference, not a required subprocess for normal Weirdo use.
Do not clone its entire filesystem/package-management CLI.

MicroPython source builds use Python generation scripts, including QSTR
processing in [py.mk](https://github.com/micropython/micropython/blob/master/py/py.mk).
Provide pinned prebuilt firmware for qualified boards so ordinary script users
need no host Python. Custom firmware/source builds retain that upstream build
dependency; replacing it would increase maintenance substantially.

## `weirdo init` experience

The intended interactive flow is board first, runtime second:

```text
$ weirdo init my-project
Board
  Guition JC4827Q343
  Custom board...

Runtime
  Rust with Embassy
  Rust without an executor (no_std)
  Arduino
  MicroPython
```

Both Rust choices use `no_std`; the distinction is the executor. This is the
target experience after qualification. Until then, show foreign runtimes as
unavailable with their reason, or omit them from selectable choices. Distinguish
available, experimental, cross-build-only and unsupported combinations by board,
chip, runtime and boot layout. Chip support alone is not runtime qualification,
especially for very small MCUs.

For a custom board, ask for a supported chip and optionally a board to copy.
Generate an editable local definition with only known fields. Do not invent
display pins, memory devices or a flash layout. Validate required fields and
explain blockers before build/upload. A catalog board also gets a pinned local
definition so edits are visible and SDK updates cannot silently change wiring.

Offer the same choices as flags for automation, proposed syntax:

```sh
weirdo init app --board guition-jc4827q343 --runtime embassy
weirdo init app --board guition-jc4827q343 --runtime rust
weirdo init app --board guition-jc4827q343 --runtime arduino
weirdo init app --board guition-jc4827q343 --runtime micropython
weirdo init app --custom --chip d121bav --runtime rust
```

Prompt only for missing fields on a TTY. In noninteractive use, return a concrete
missing-option error. Use `--custom --chip CHIP` to start from a chip or
`--custom --from BOARD` to copy a board. Pass `--runtime` to select the framework. Reject conflicting selections, write projects atomically and leave
existing destinations unchanged on failure.

Use schema 1 with named environments. The `framework` field selects Rust,
Arduino or MicroPython. For Rust, `executor` selects `none` or `embassy`.
Keep the boot layout explicit in the resolved configuration.

Build dispatch becomes Rust/Cargo, Arduino/Arduino CLI or MicroPython/upstream
tools. All produce validated artifacts for the same chip transport layer.
Keep artifact type explicit. Firmware `flash` replaces firmware; `monitor` opens
the console or REPL; MicroPython `run main.py` executes a script in VM RAM once a
compatible VM is present. Reject a missing/mismatched VM with instructions rather
than silently reflashing it. Persistent script deployment needs an explicit
filesystem operation, with syntax settled when filesystem support lands.

## Delivery order and acceptance

1. **Configuration and Rust init.** Add board/custom selection and both Rust
   templates, migration tests and deterministic noninteractive behavior. Prove
   relocated projects build and the no-executor template contains no Embassy
   executor/time driver dependency.
   The Rust add/remove/lock/sync/tree adapter is also implemented, keeping
   Cargo.toml and Cargo.lock authoritative.
2. **C ABI proof.** C/C++ conformance, generated headers, ownership/error tests
   and D121 firmware links are implemented. The SRAM C/C++ probes use about
   12 KiB before the reserved stack. Q343 SRAM foreign entry, constructors,
   console and timing passed on hardware. Electrical GPIO behavior and repeated
   boot/recovery remain to be qualified.
3. **D121 larger-image proof.** Validate executable PSRAM, ownership handoff,
   partitions and loader recovery before promising foreign runtime availability.
   Test bad lengths, entries, overlaps, identities and corruption before writes.
4. **Arduino vertical slice.** Run `setup`/`loop`, serial and timing on Q343, then
   validate Wire/SPI on connected devices. Add CLI/IDE packaging checks and
   ordinary Arduino library examples with isolated, pinned project dependencies.
   Publish an explicit API support matrix.
5. **MicroPython vertical slice.** Boot to REPL; exercise exceptions, GC pressure,
   Ctrl-C and repeated soft resets, then machine buses and filesystem. Prove
   Weirdo/mpremote interoperability. Display/touch tests must cover retained
   buffers, releases and soft reset during presentation. Add locked host package
   preparation and explicit device library deployment.
6. **First-party distribution.** Pin upstream sources/toolchains, package qualified
   binaries and Arduino platform releases, retain source/license notices, and
   test through Weirdo and native tools. Add user examples and public docs when
   these paths work.

The ABI and memory-loader feasibility checks precede broad adapter work.
Arduino and MicroPython now have explicitly experimental `init` templates,
following the owner's request to scaffold the implemented runtime subset.
Generated projects must state remaining API limitations and must not imply
that a custom board has hardware qualification. Relocated template builds are
part of `scripts/check-foreign-projects.sh`.
