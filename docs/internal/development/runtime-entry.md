# Runtime entry and example ownership

The dated implementation notes below preserve the entry refactor's original
build results. Later hardware qualification is recorded in the
[reorganized firmware check](validation/jc4827q343-reorganized-flash-2026-10-27.md)
and [runtime expansion record](validation/runtime-expansion-2026-10-31.md).
Use [runtime ownership](../../src/content/docs/rust.md) for current application instructions.

The HAL's `entry` attribute is a small procedural macro. It accepts a private,
synchronous `fn() -> !` and generates the sole C-ABI `main` export. The callback
is nested in that unsafe export, preventing a second call from ordinary safe
application code. It rejects async, unsafe, generic, parameterized and returning
entry signatures. It does not allocate, create an executor or replace the D121
assembly startup.

Async applications use Embassy's existing
`#[embassy_executor::main(entry = "weird_hal::entry")]`. Embassy creates the
executor and main task; the HAL attribute handles the assembly boundary. The
main task awaits the application's primary loop instead of allocating a second
task just to transfer startup state. Synchronous device setup stays outside the
async state machine where practical. Blocking diagnostics and agents use the
HAL attribute directly.

With `embassy-time-driver`, chip initialization enables interrupts after the
time driver is initialized. Applications no longer need a manual enable call.
PSRAM and panel setup now run during the first poll of the main task, before its
first await. This is a hardware-relevant sequencing change requiring a physical
regression test even though the driver sequence and touch reset delays remain.

## Safe initialization boundary

The runtime privately records completion of startup. Startup drains inherited
DMA and uses a linker layout keeping executable code, vectors, statics, heap and
stack in SRAM. The unique PSRAM/QSPI tokens prevent another safe owner. There is
no safe uninitialized-PSRAM allocator, stack switch, XIP API or general DMA API
that can invalidate those guarantees.

`Instance::initialize_from_runtime` and `Qspi::from_runtime` check that startup
ran before touching hardware. The board PSRAM helper calls the former. Existing
cache, memory-map, timing and chip-identity checks still apply. A missing runtime
returns `Startup`. Unsafe low-level constructors remain for foreign runtimes;
their callers must establish the same execution and memory conditions.

Future DMA, XIP, cached-memory or stack-switching support must revisit this
boundary. The startup marker alone cannot certify arbitrary additional memory
users. Custom linker/startup integration must uphold the documented SRAM runtime
contract, just as it must uphold the initialization of Rust statics and stacks.

## Source layout

`examples/d121/src/bin/` contains the console and interactive applications. They contain no explicit unsafe blocks, exported C entry symbols,
manual executor storage or direct register access. Generated applications follow
the same entry pattern. `docs/internal/development/firmware/d121` contains
controller inspection, physical memory tests and async panel acceptance tests.
`crates/weirdo/firmware/d121` contains the CLI loader payloads. Each package
supplies its own halt-on-panic policy.

The ROM re-entry diagnostic still has an unsafe handoff because its caller must
drain peripherals and abandon the application stack. The read-only factory
inspector and raw register diagnostics retain their specific unsafe contracts.
Those operations are not made safe by hiding them behind an unchecked wrapper.

## Validation, 2026-10-27

`scripts/check.sh` passed, including entry signature tests, host tests, Clippy,
both chip feature matrices, all presets, relocated SDK/custom application builds,
rustdoc and graphics comparisons. The optional console-register diagnostic also
passed its targeted Clippy check and is now included in the standard script.
The dependency audit passed for all five workspaces. Local logs are
`/tmp/weird-hal-async-entry-final-check.log`,
`/tmp/weird-hal-entry-diagnostics-check.log` and
`/tmp/weird-hal-async-entry-audit.log`.

The persistent interactive ELF has exactly one `main` export. Its static
allocation ends at `0x30046f48`, leaving 184 bytes before the reserved stack at
`0x30047000..0x30048000`. The stack reservation remains 4 KiB; no maximum runtime
stack measurement is implied. No firmware was flashed during this change.

The updated Weirdo executable was installed from `crates/weirdo`. Its bundled
SDK successfully built `q343-flash` from `examples/d121`; see
`/tmp/weird-hal-entry-installed-build.log`. All 47 Markdown files passed local
link checks. The installed CLI and generated project template both contain the
new entry integration.

## Interactive application simplification, 2026-10-27

The interactive entry now constructs devices, spawns telemetry, and awaits a
fallible UI loop. Example-local helpers contain device construction, named
failure codes, contact history and serial encoding. No new dependency or unsafe
application wrapper was introduced. Initialization order, five-contact handling,
physical buffer histories, clipping, release counters and the 59-byte status
format remain intact. Runtime errors disable the backlight while the main task
retains device ownership and telemetry continues.

The reporting task now sends its snapshot with the HAL's interrupt-driven
`write_byte().await`. Touch I²C and drawing remain synchronous. Startup UART
messages still use blocking writes before application polling begins.

The buffer selector is a boolean, keeping indexing within the two physical
buffers. This also allowed LLVM to remove enough code to retain the async UART
task within the existing SRAM budget. The persistent 396 MHz image ends at
`0x30046db4`; static allocation ends at `0x30046fd0`, leaving 48 bytes before
the unchanged 4 KiB stack reservation. This is link-time capacity validation,
not a measurement of maximum stack use. Further growth can require a different
memory layout; do not silently reduce the stack reserve to make a build fit.

`scripts/check.sh` passed after these changes. Renderer tests now exercise the
application's `Scene` against a full redraw across alternating buffers, overlaps,
reordered contacts and releases. A telemetry test verifies the exact wire format,
peak contact count, release count, heartbeat cadence and failure status. The
check log is `/tmp/weird-hal-clean-async-check.log`. No firmware was flashed;
physical regression of the entry sequencing and async reporting remains pending.

The installed Weirdo was rebuilt from `crates/weirdo`. Its bundled SDK built
`q343-flash` successfully with the same linked boundaries and one `main` export;
see `/tmp/weird-hal-clean-async-installed-build.log`. Links in the changed user
documentation resolve locally.

## Example module organization, 2026-10-27

The example package's `src/lib.rs` now declares `interactive`, `multitouch`, and
optional `diagnostics` modules. Binaries use normal library imports. The portable
renderer and telemetry live together in `src/multitouch/`; the desktop simulator
depends on the example library through Cargo with default features disabled and
only `multitouch` enabled. Board generation, runtime activation and the panic
handler are restricted to bare-metal targets. There are no `#[path]` source
includes left in the examples.

Small cross-crate wrappers carry inline hints so this organization still fits
the persistent SRAM image. The linked image ends at `0x30046d28`, and statics end
at `0x30046f40`, leaving 192 bytes before the unchanged 4 KiB stack reserve.
`scripts/check.sh` passed, including all firmware presets, custom boards,
diagnostic features and the simulator's normal library imports. The log is
`/tmp/weird-hal-example-layout-check.log`. This change did not flash hardware.
