# weird-hal-ffi

weird-hal-ffi is an experimental, allocation-free C ABI over `weird-hal` for
runtime integrations. The Arduino and MicroPython runtime adapters in
[`runtimes/`](../../runtimes/README.md) use it. Native Rust applications should
use the HAL directly. This crate is unpublished.

The ABI covers GPIO input and output, the board's configured console UART,
independently owned general UARTs and I2C buses, hardware and software SPI, ADC
inputs, PWM outputs, GPIO interrupts, raw storage within a configured NOR
partition, display and touch devices, monotonic time, a busy-wait delay, global
interrupt masking, watchdog feeding and whole-chip reset.

CH32X035 builds add the PIOC, op-amps, comparators, touch keys, composite USB
HID and MIDI, and a USB-PD sink. The C8T6 also gets an I2C target. Other
platforms return `WEIRD_NOT_SUPPORTED` for these. Backends without sleep,
stop/standby or VDD monitoring return `WEIRD_NOT_SUPPORTED` for those calls.

The D121 adapter goes through existing HAL owners and drivers and never
accesses registers directly. The ABI exposes no allocation or filesystem
operations. MicroPython builds its filesystem on the block adapter.

## Integration

A platform archive initializes its board through the existing HAL runtime. It
then passes its pin allocator and configured console to
`install(Platform::new(...))`. `Console` converts from any of the four D121
UART owners through `From`. You can install only once. A rejected `install`
hands its resources back unchanged. The archive supplies its own application
entry and panic policy. This crate supplies neither, so it can share a
runtime's existing startup and interrupt ownership.

Link the generated [weird_hal.h](include/weird_hal.h) with the matching Rust
static archive. Check `weird_abi_version() == WEIRD_ABI_VERSION` before other calls.
ABI revision 10 is experimental and requires an exact match. C and C++ callers
get fixed-width integer statuses, integer handles and `repr(C)` result records.

A console polling loop looks like this:

```c
WeirdResult uart = weird_console_open();
if (uart.status != WEIRD_OK) {
    /* Report an unavailable console to the application. */
    return;
}
const uint8_t message[] = "hello\r\n";
WeirdResult sent = weird_console_write(uart.value, message, sizeof(message) - 1);
/* Consume sent.value bytes, including when sent.status is WEIRD_WOULD_BLOCK.
   Yield to the runtime before retrying the remainder. Poll
   weird_console_flush(uart.value) for physical transmission completion. */
```

The console is 8N1 at the resolved board's baud rate. Opening it does not change
its configuration. Closing the handle keeps the UART and its pins reserved for
the board console, and neither drains nor discards pending bytes.

## Display and touch devices

Board startup registers initialized devices with `Platform::add_display` and
`Platform::add_touch` before `install`. Each call returns the device's index.
If the registry is full, the call hands back the hardware owner unchanged. The
registry holds up to four displays and four touch controllers without
allocating. Display and touch counts and lifetimes are independent. On the
D121, `Display` wraps an owned `Scanout`, and `Touch` wraps an owned GT911 bus
and its control pins. The Q343 installs one of each.

`weird_display_count` and `weird_touch_count` return the number of installed
devices. `weird_display_open(index)` and `weird_touch_open(index)` return
handles in the same generation-checked namespace as GPIO and console. Opening a
device twice returns `WEIRD_BUSY`. An index with no device returns
`WEIRD_NOT_SUPPORTED`. Drawing, presentation, dimension queries and touch
polling all require the matching handle.

`weird_close` releases the foreign claim on a device. The controller and
framebuffer owners stay installed, even after a presentation fault, so closing
never frees memory the display is still scanning out. The next open gets a new
generation. `weird_release_all` revokes every handle during runtime teardown.
Touch polling only copies contacts, and it reports "no fresh report"
differently from "all fingers released". No foreign framebuffer pointer or Rust
borrow escapes an ABI call.

## Ownership and memory contracts

- Display and touch handles are independent and retain hardware ownership.
  Enable the `display` or `touch` feature on its own and install the matching
  owners. Without them, the counts are zero and opens return
  `WEIRD_NOT_SUPPORTED`. Touch reports not-ready differently from released.
  Coordinates are copies, and the ABI exposes no foreign framebuffer pointer.
  Presentation blocks up to the driver's timeout and keeps both buffers on
  failure. Display and touch owners and reserved pins survive
  `weird_release_all` and a VM soft reset. Both release and invalidate every
  foreign handle.
- Make all calls from one foreground execution context. GPIO callbacks are the
  one exception, and they run as ISRs. A callback must be bounded and
  non-nesting, and must not block, allocate or re-enable interrupts. A
  nonblocking borrow guard rejects overlapping calls with `WEIRD_BUSY`. An ISR
  that tries an FFI operation while foreground code owns the platform gets
  `WEIRD_BUSY` too. Short critical sections cover only acquisition and release,
  never a transfer or delay. The target runtime must supply a
  `critical-section` implementation. On the D121, the `rt` feature supplies the
  upstream RISC-V single-hart implementation.
- One table holds up to 16 live peripheral handles, counting console, storage,
  display, touch and watchdog claims. Each handle carries a generation, and the
  table rejects stale handles and handles of the wrong kind. When a slot's
  generation runs out, the slot retires instead of wrapping. Handles are valid
  only within the current boot.
- GPIO ownership comes from the HAL allocator passed to `install`. A pin number
  alone never creates an owner. D121 pin IDs are `bank * 32 + pad`, with A=0
  through E=4. A valid pad ID does not mean the package bonds that pad out or
  that the board wires it safely. Check the schematic before you configure a
  pad.
- Closing a GPIO handle leaves the pin as a floating input. `weird_release_all`
  closes and invalidates every foreign handle and keeps the installed platform.
  It does not globally reset peripherals, initialize PSRAM or rerun startup. A
  runtime must finish its console protocol before a soft reset.
- UART operations poll, process at most `WEIRD_MAX_TRANSFER` bytes, and keep no
  pointers. They use no DMA and no callbacks. On `WEIRD_WOULD_BLOCK` or
  `WEIRD_IO`, the partial byte count is still valid. A call with an empty buffer
  still needs a valid console handle. A read returns `WEIRD_OK` if it made any
  progress. A write returns `WEIRD_OK` only when it queued every requested byte.
- A nonempty write buffer must be readable and initialized. A nonempty read
  buffer must be writable and exclusively accessible during the call, but does
  not need to be initialized. Both must fit in a single allocation and must not
  alias Rust-owned state or peripheral registers. Pass null only with zero
  length. Runtime checks cannot prove that an arbitrary C pointer is valid.
- A GPIO IRQ callback keeps its function and context until detach or close, so
  their storage must stay valid until then. No other operation keeps a foreign
  buffer. The ABI has no C enums, Rust references, heap allocations or futures.
  Rust must not unwind into C. Foreign exceptions and MicroPython non-local
  jumps must not cross a live Rust frame.

`weird_time_now` reads the existing platform counter. `weird_delay_us` is a
blocking setup delay that leaves interrupts unmasked. It is not an async sleep.
An event loop should compare timestamps and yield between polls.

## Features

The `soft-spi` feature runs `bitbang-hal-ng` over owned HAL GPIO. A transfer
may use one buffer for both directions in place. The driver rejects any other
overlap. Chip select stays an explicit GPIO owner.

The `storage` feature installs an owned `Nor<Qspi>` partition with 4096-byte
erase blocks. Every offset is relative to that partition, and the handle cannot
reach firmware regions. Program checks erased-bit constraints and reads back
the written data. Erase is a separate, explicit call. Closing the handle keeps
the NOR controller and its pads reserved, and a later open can claim it again.
The MicroPython VM uses upstream LittleFS2 and keeps the owners until file
finalizers finish during a soft reset.

On CH32X035, weirdo enables only the feature groups the linked sketch calls:
`analog`, `analog-front`, `irq`, `storage`, `i2c`, `i2c-target`, `spi`, `pioc`,
`usb-hid`, `usb-midi` and `pd-sink`. `i2c`, `i2c-target` and `spi` are
LQFP48-only.

## Watchdog and reset

Open a watchdog handle with `weird_watchdog_open` and feed it with
`weird_watchdog_feed`. Closing the handle returns register ownership but does
not stop the counter. `weird_reset` performs an explicit hardware reset. It
does not flush application files. Raw reset flags are chip-specific.

## Bus and display operations

Use `weird_i2c_segment` for all master transfers. Set `stop=1` for a
complete transaction or `stop=0` to hold the bus for a repeated START. Check
for address NACK, data NACK and timeout as well as general bus errors.

`weird_display_blit_rgb565` synchronously clips and copies a
little-endian RGB565 byte buffer with an explicit pixel stride and byte length.
The caller must keep the source readable and unchanged during the call. The
source does not need to be aligned. The call keeps no source pointer and lends
none to DMA. Presentation is a separate step. Arduino and MicroPython wrap this
same operation.

Use `weird_i2c_target_open` and `WEIRD_I2C_TARGET_BUFFER` for a
seven-bit I2C target. Its receive and request callbacks run from the I2C
interrupt, outside the foreground borrow. If a callback interrupts a
foreground FFI call, the callback's own FFI calls return `WEIRD_BUSY`; the
interrupted call is unaffected. Only CH32X035C8T6 implements it. Other platforms return
`WEIRD_NOT_SUPPORTED`. On CH32, `weird_spi_transfer` uses DMA directly on SRAM
buffers of 16 bytes or more for the duration of the call.

## CH32X035 PIOC (`pioc` feature)

- `weird_pioc_open` claims the board's `[pioc]` pins.
- `weird_pioc_load`/`start`/`stop`/`reset` control a program.
- `weird_pioc_write_sram` fills `RDCODE` data.
- The shared data registers and the nonblocking
  `weird_pioc_send`/`weird_pioc_receive` mailbox talk to the program.
- `weird_pioc_neopixel_show` drives WS2812 LEDs with the built-in program.

Other chips, and boards without `[pioc]`, return `WEIRD_NOT_SUPPORTED`. See the
[CH32X035 guide](../../docs/src/content/docs/chips/ch32x035.md).

## Building and validation

Pinned cbindgen 0.29.4 generates the header from the Rust exports:

```sh
cargo install cbindgen --version 0.29.4 --locked
sh scripts/check-ffi.sh --update-header
sh scripts/check-ffi.sh
```

`check-ffi.sh` compiles and runs C11 and C++17 conformance tests against the
explicit host fixture. It then links RV32IMAC/ILP32 firmware against the real
D121 archive and validates the images with weirdo. The check needs an LLVM
installation with a RISC-V backend, which Apple's system clang lacks. If the
script cannot find LLVM, set `FFI_LLVM_BIN` to that installation's `bin`
directory. `CC` and `CXX` select the host test compilers.

The `host-test` feature is a simulated conformance fixture and nothing more.
Bare-metal builds reject it, and it never stands in for a hardware
implementation.

The [development probe](../../docs/internal/development/ffi/README.md) owns the
static archive's startup glue and C++ constructor runner. The script checks
firmware links and host conformance. `scripts/check-micropython-devices.sh`
also tests device-object behavior in a real host MicroPython VM. Physical
acceptance applies only to the image and board recorded in the
[runtime evidence](../../docs/internal/development/validation/foreign-persistent-2026-10-28.md).

Watchdog feeding, expiry and reset are tested on Q343 hardware. The
[watchdog clock record](../../docs/internal/development/validation/watchdog-clock-2026-11-01.md)
covers timing, persistent MicroPython and recovery checks.
