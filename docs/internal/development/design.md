# Library design

The application should have one public entry point, `weird-hal`. Implementation
belongs in small backend crates grouped by compatible register blocks and CPU
requirements. Start with `weird-hal-artinchip` and split it if later ArtInChip
families have substantially different runtimes. Unrelated vendors get their own
backends. Optional dependencies keep unused backends out of each firmware build.

This follows the existing weird.parts project: inexpensive, available chips
that need better documentation, consistent pinouts, and tested examples.

## What belongs in each layer

The backend owns register access, clock/reset controllers, pin multiplexing,
interrupts, peripheral ownership, DMA rules, and blocking and async drivers.
Start with a small, reviewed set of register definitions when there is no usable
SVD. Add or generate a separate peripheral-access crate when that becomes useful.
Record the vendor manual revision and SDK commit behind each definition.

The public crate forwards the selected backend as `weird_hal::chip` and exposes
the standard `embedded-hal` and `embedded-hal-async` traits. Those traits are the
shared contract for SPI, I2C, GPIO, and delays. `embedded-io` and
`embedded-io-async` provide the UART byte-stream contract. Do not create a second set of generic
peripheral traits or force displays, codecs, and accelerators into a universal
API. Preserve chip-specific functions under the backend.

A board package owns pin names, oscillator configuration, flash geometry, boot
settings, and usable memory layout. A board may consume a UART and two pins to
return a ready-to-use console. Drivers must still work for a custom board that
uses the chip crate directly. See [board requirements](../../../boards/README.md).

Board wiring now has a shared TOML representation. `weird-board-config` validates
it and generates Rust board helpers plus an application linker script. The CLI
resolves named environments, selects one chip feature, and checks the embedded
configuration fingerprint before upload. Custom boards need no upstream board
crate. The fixed Q343 crate uses the same catalog manifest; it always represents
Q343 and does not inherit a custom application's configuration. See
[custom board integration](../../src/content/docs/hal/board-files.md) for the implemented schema and limits.

The firmware application owns tasks, executor selection, panic behavior, and
which optional peripherals are actually constructed. The D121 backend
provides the optional `rt` implementation for SRAM entry, traps, and critical
sections. The firmware package owns the linker layout.

## Features

Use exact chip names as selectors, with no default. Today these are `d121bav` and
`d121bbv`. The first attached board is D121BAV. With no selector the library is
useful for portable code, but no selected `chip` module exists. Hardware
initialization exists only on bare-metal RISC-V with a selected chip.

Cargo features are additive across a dependency graph. Two dependencies can
accidentally enable two chips. Compile errors in the public crate and backend
reject that case. Add new selectors to the conflict checks and CI together.
Do not treat the Cargo resolver as an exclusive-choice mechanism. See
[Cargo's feature guidance](https://doc.rust-lang.org/cargo/reference/features.html#mutually-exclusive-features).

Keep integration features separate from hardware selection:

- `async` enables executor-independent async traits and, as implemented, async
  peripheral drivers. It must not pull in an executor or a global clock.
- `embassy` enables `async` and the Embassy time API. It does not supply a global time driver.
- `rt` enables the E907 startup and single-hart critical sections.
- `embassy-time-driver` adds the D121 timer and implies `embassy` and `rt`.
  Applications with another global driver leave this feature disabled.
- `embedded-graphics` adds standard drawing traits to CPU framebuffer storage.
  It does not enable a chip, display controller, allocator, or executor.
- Add optional tracing, USB, or display integrations only with working code.
  Avoid empty `arduino` and `micropython` features that imply working ports.

Board selection belongs in the package dependency, not an ever-growing list of
`board-*` features on the HAL. A board crate may forward additive options such
as `embassy`. Two incompatible board configurations should not silently merge.
Build firmware for different chips in separate Cargo invocations, even if their
applications share a repository. Keep host `std` features in their own workspace.

## Embassy first

An async function alone does not make a chip Embassy-ready. The D121 port needs:

1. Verified boot and trap entry, interrupt control, and a sound critical-section
   implementation appropriate to the single-core runtime.
2. A monotonic hardware counter and alarm interrupt implementing
   `embassy-time-driver::Driver`, with a timer queue and tested wakeup races.
3. An executor idle/wake path that works with the E907 interrupt controller.
4. Peripheral futures that register wakers, handle errors, and safely cancel
   outstanding transfers. DMA buffers must remain valid until hardware stops.

Use the upstream executor where its assumptions match the verified runtime.
Its RISC-V platform uses `WFI`; the D121 runtime configures CLIC and E907 WFE
mode so pending interrupts can wake it while global interrupts are masked. Do not assume an unmodified generic RISC-V startup or timer
address works. See the [executor platform documentation](https://docs.rs/embassy-executor/0.10.0/embassy_executor/)
and [time-driver interface](https://docs.rs/embassy-time-driver/0.2.2/embassy_time_driver/trait.Driver.html).

The host example already exercises the upstream executor and time driver through
the shared async delay trait. It deliberately uses simulated GPIO. The portable
example also compiles without `std`. The separate `examples/d121` application
links and boots on the JC4827Q343, using the real D121 time driver.

## Arduino and MicroPython adapters

Keep low-level chip drivers usable without Embassy or allocation. Blocking
drivers should use hardware polling, not secretly start an async executor.
Async drivers can share register operations while adding interrupt-driven waits.
Use unique peripheral and pin ownership in Rust. Do not expose cloneable MMIO
handles or safe constructors that permit competing owners.

`weird-hal-ffi` provides fixed-width statuses, caller-owned buffers and
generation-checked handles. The shared `runtimes/d121` bootstrap links it into
a static archive, initializes the board and owns interrupts and critical
sections. Arduino supplies C++ APIs and its heap; MicroPython supplies its VM,
GC, `machine` bindings, filesystem, REPL and event hooks. Rust references, trait
objects, futures and unwinding never cross the C ABI.

Weirdo builds and links both runtimes using pinned tools with matching RISC-V
ISA and ABI settings. Display/touch and other optional capabilities still use
shared board definitions and HAL owners. Runtime scheduling remains specific
to the language. See the [supported subsets](../../reference/support.md) and
[maintenance requirements](runtime-support.md) before extending an adapter.
