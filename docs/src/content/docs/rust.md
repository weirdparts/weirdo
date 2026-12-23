---
title: "Rust and Embassy"
---

[Choose a working example for your chip](/hal/) or use this page to configure a project.

Start in `src/main.rs`. You can write a loop that does one thing at a time
or use **Embassy** on supported chips to let other tasks run while one
waits for data or a timer. Try [blinking an LED while handling USB input](/hal/embassy/)
on Chiare.

The `weird-hal` library gives your Rust program access to the board's
hardware. It works without the Rust standard library (`no_std`) or a
memory allocator. Drivers that use `embedded-hal` or `embedded-io` can
use the same interfaces here, including their async versions. Chip-specific
features live in `weird_hal::chip`.

:::note
The APIs are experimental and the crates are not published yet. Projects use
the SDK that ships with `weirdo`.
:::

## Start a project

For a custom D121 board, start with an Embassy project. For Chiare use
`--board chiare`. [Diretta](/hal/diretta/) accepts
`--board diretta`. Add `--runtime embassy` for the [two-task starter](/programming/embassy/).

```sh
weirdo init my-app --custom --chip d121bav --runtime embassy
```

Use `--runtime rust` for a project without an executor. The project contains:

| File | Purpose |
| --- | --- |
| `weird.toml` | Environments: board, executor (`embassy` or `none`), boot method, stack and heap size |
| `boards/` | A local snapshot such as `chiare.toml`, `diretta.toml` or `custom.toml` |
| `Cargo.toml` | Your firmware crate, with `weird-hal` as a path dependency |
| `build.rs` | Calls `weird_board_config::configure()`, which generates the board module and the linker script |
| `src/main.rs` | The application |
| `vendor/weird-hal` | The SDK, pinned with relative Cargo paths |

`build.rs` generates the board module from the board definition at build
time. `src/main.rs` includes it with:

```rust
#[allow(dead_code)] // Applications choose which board resources to use.
mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}
```

The module provides `board::init()` and helpers for the resources the
board declares. On D121 these can include a console, PSRAM, display and touch.
Helpers with a `try_` prefix return the resources if initialization fails.
Examples are
`board::try_console`, `board::display::try_take` and
`board::touch::try_take`. After the first build, weirdo builds with
`--locked`, so keep `Cargo.lock`. Add libraries with `weirdo add NAME@VERSION`
and remove them with `weirdo remove NAME`. See
[Your first project](/) and the
[CLI reference](https://github.com/weirdparts/weirdo/blob/main/docs/reference/weirdo/cli.md).

## Entry points

These examples show D121 startup. Use the generated entry point for
[Chiare](/boards/chiare/) or [Diretta](/hal/diretta/) because the
return type of `board::init()` varies by target.

**Embassy**

```rust
#[embassy_executor::main(entry = "weird_hal::entry")]
async fn main(spawner: embassy_executor::Spawner) {
    let mut p = board::init().unwrap();
    // Initialize devices, spawn tasks and await application work.
}
```

Embassy creates the executor and the main task. The HAL entry attribute
exports the startup symbol. It also checks that Embassy's generated function
is a private synchronous `fn() -> !`. On the D121, `board::init()` starts the
Embassy time driver and then enables interrupts. You do not allocate executor
storage or enable interrupts yourself.

The project needs `embassy-executor` with the `platform-riscv32` and
`executor-thread` features, and `weird-hal` with `embassy-time-driver`.
`weirdo init --runtime embassy` sets both up.

**Rust**

```rust
#[weird_hal::entry]
fn main() -> ! {
    let mut p = board::init().unwrap();
    // Use blocking drivers. This function never returns.
}
```

Blocking D121 applications put `#[weird_hal::entry]` on `fn main() -> !`. There is
no executor, and you need no time driver. `weird-hal` needs the `rt` feature.

Neither attribute installs Embassy by itself, selects a chip or supplies a
panic policy. Provide a `#[panic_handler]`. The generated projects use one
that spins forever. The entry attribute needs the `rt` feature. On D121 the examples
use the supplied SRAM startup and linker script. Code that brings its
own startup must provide its own entry and leave `rt` off.

On D121, `board::init()` returns `Some(Peripherals)` once and `None` after that. Each
field is a unique token: `pins`, `console`, `psram`, `display`, `touch_bus`,
`qspi`, `spi1`, `adc`, `pwm`, `watchdog`, the remaining UARTs and I2C
controllers, and the clock owner. Drivers consume the tokens and pins they use,
so two drivers cannot claim the same hardware.

## Cargo features

`weird-hal` has no default features. Select exactly one chip per firmware
build. Features are additive, but `--all-features` fails because it selects
two chips. With `weirdo init`, the board definition picks the chip and the
generated `Cargo.toml` enables the rest.

| Feature | Provides |
| --- | --- |
| `d121bav`, `d121bbv` | D121 chip selection |
| `ch32x035g8u6`, `ch32x035c8t6` | CH32X035 chip selection (QFN28 or LQFP48) through upstream `ch32-hal` |
| `ag32vf303kcu6` | AG32VF303KCU6 with SRAM and flash boot |
| `rt` | The selected chip's startup, interrupt dispatch and single-hart critical section |
| `async` | `embedded-hal-async` and `embedded-io-async`. D121 UART futures also need `rt` |
| `embassy` | `async` plus the Embassy time API as `weird_hal::time`, without an executor or time driver |
| `embassy-time-driver` | `embassy` and `rt` plus the chip's global Embassy time driver |
| `embedded-graphics` | `DrawTarget` for the RGB565 framebuffer. See [Graphics](/rust/graphics/) |
| `nor` | `weird_hal::nor`, SPI NOR storage with `embedded-storage` traits |
| `gpio-irq` | GPIO interrupt callbacks. Includes `rt` |
| `i2c-probe` | Address-only I2C probes on the D121. See [I2C and touch](/rust/i2c-touch/) |

### On the D121

- `d121bav` or `d121bbv` selects the backend. On the bare-metal RISC-V target
  you get GPIO, blocking UART, blocking I2C, CPU clock configuration, PSRAM,
  display, the QSPI command transport, SPI1, ADC and PWM. SPI1, ADC and PWM
  still await electrical qualification.
- `rt` installs the D121 startup and trap dispatch, with the upstream `riscv`
  crate's single-hart `critical-section` implementation. It masks local machine
  interrupts and restores their previous state. It is not a multicore lock.
- `async` exposes the async traits. It does not make every peripheral
  interrupt-driven. D121 UART read and write futures also need `rt` for
  interrupt dispatch. I2C stays blocking. Display presentation polls with a
  delay you pass in.
- `embassy-time-driver` installs the global 4 MHz core timer driver. Its queue
  is Embassy's integrated task queue, so use it with Embassy task wakers, not
  arbitrary executor wakers. A different executor needs a generic timer queue
  or its own time driver.
- `gpio-irq` adds owned input callbacks (`Input::listen`) and GPIO bank
  interrupt dispatch. Firmware without it does not reserve callback tables.
- `nor` adds `weird-nor`, its `embedded-storage` adapters and the QSPI
  `CommandBus`. QSPI ownership, raw commands and the QSPI `SpiDevice` do not
  need it.
- `embedded-graphics` adds the framebuffer's `embedded-graphics-core`
  `DrawTarget`. Drawing primitives and fonts stay application dependencies.
- `usb` and the other USB features are CH32 only. Selecting them with a D121
  part is a compile error.

`rt-psram` is an experimental second-stage startup for the internal checked
PSRAM loader. Do not select it in applications.

### On the CH32X035

For CH32X035, `ch32x035g8u6` or `ch32x035c8t6` selects upstream `ch32-hal`, and
`rt` selects its QingKe startup. `embassy-time-driver` uses upstream's SysTick
driver. `time-driver-tim2` uses TIM2 instead, and the HAL then refuses TIM2 PWM.

| Feature | Provides |
| --- | --- |
| `usb` | Interrupt-driven USB CDC console and the 1200-baud ROM entry request |
| `usb-hid`, `usb-midi` | A HID interface or a USB-MIDI function beside the console |
| `panic-handler` | Records crashes, resets, and enters ROM after repeated crashes |
| `gpio-irq` | weird-hal's callback EXTI driver. Conflicts with `async-exti` |
| `async-exti` | Upstream's async `ExtiInput`. Conflicts with `gpio-irq` |
| `buffered-uart` | Interrupt-buffered USART1 to USART4 with routes chosen at run time |
| `i2c-irq` | I2C1 target mode and, with `embassy`, the async master |
| `usbpd` | USB-PD sink transport for the `usbpd` policy engine. Implies `time-driver-tim2` |
| `pd-sink` | A compact interrupt-driven USB-PD sink. Conflicts with `usbpd` |
| `pioc` | The PIOC co-processor. Needs a board `[pioc]` section |
| `time-driver-tim2` | Upstream's TIM2 Embassy time driver instead of SysTick |

See [CH32X035](/chips/ch32x035/) for its status and board requirements.

### On the AG32VF303KCU6

For Diretta, `ag32vf303kcu6` selects the Rust driver for the processor
and its FPGA. Enable `rt` for the generated entry point. When the project
defines circuits, `board::init()` loads them and returns two groups of
handles. Use `board.chip` for the processor's internal devices and
`board.fabric` for the circuits you selected.

New Diretta projects include a `usb0` circuit in `weird.toml` for automatic
uploads and [USB serial](/hal/ag32/#usb-serial). The `usb` Cargo feature
is for CH32X035. The Diretta Embassy template enables `embassy-time-driver`
and uses the IMC target with single-core critical sections. It reserves
countdown timers 2 and 3. Use 0 or 1 for your own timer. The `nor`
feature is unavailable on AG32. See [Diretta in Rust](/hal/diretta/)
and the [USB upload guide](/hal/diretta-usb/).

## Runtime ownership

A firmware binary has exactly one startup and vector owner, exactly one
critical-section implementation and at most one global Embassy time driver.

- The HAL's `rt` feature is the startup owner. Leave it off only when you
  supply your own startup. Then you also provide the entry, interrupt routing
  and critical section.
- `embassy-time-driver` is the time driver. Do not add another.
- The first-party Arduino and MicroPython runtimes reuse the Rust startup,
  interrupt routing and critical sections. They do not install the Embassy time
  driver. Their common D121 startup owns interrupts, PSRAM and the required
  BOOT recovery.
- Interrupt-driven D121 UART depends on the supplied runtime. With another
  startup, use blocking UART until you integrate interrupt dispatch.

In `weird.toml`, `executor = "embassy"` selects the Embassy integration.
`executor = "none"` rejects the Embassy example presets. Custom manifests
choose their own dependencies.

## Memory budget

On D121, the default Rust program runs from the chip's on-chip SRAM. The ROM reserves 12 KiB and
the image header takes 256 bytes. About 19.75 KiB remain for code, data, heap
and stack. The default stack is 4 KiB and the default heap is 0 bytes. Set
them in `weird.toml`:

```toml
[env.prototype.memory]
stack_size = 4096
heap_size = 0
```

`stack_size` accepts 4096 to 16384 bytes in steps of 16. If the image does not
fit, the link fails with `Firmware needs more than SRAM budget`. Optimize for
size first. The generated `Cargo.toml` uses `opt-level = "s"`. Graphics code
with a font usually needs `"z"`:

```toml
[profile.release]
opt-level = "z"
```

Large data goes in [PSRAM](/chips/d121/psram/). The bundled `interactive`
example builds with `opt-level = "z"` and uses a 4 KiB stack with no allocator.

## Debugging traps

Pass the firmware ELF to the monitor, and it decodes labelled trap addresses
to source locations:

```sh
weirdo monitor --elf target/weirdo/prototype/riscv32imac-unknown-none-elf/release/app
```

The path follows the environment name (`prototype` here) and the binary name
from `Cargo.toml`. The monitor uses a serial port even when a probe loaded the firmware.

## Portable code

Drivers and application logic written against the standard traits build on
the host as well as on the chip. The
[`examples/portable`](https://github.com/weirdparts/weirdo/tree/main/examples/portable)
crate holds a `no_std` async blink helper, and
[`examples/embassy-host`](https://github.com/weirdparts/weirdo/tree/main/examples/embassy-host)
runs it on the desktop with Embassy's `std` time driver:

```sh
cargo run --locked --manifest-path examples/embassy-host/Cargo.toml
```

See [Examples](https://github.com/weirdparts/weirdo/blob/main/docs/reference/host-examples.md) for projects to run on the host.

## Use the HAL without weirdo

Enable the exact chip feature on `weird-hal` and select one runtime owner.
For a project-local board definition, use `weird-board-config` as a build
dependency and call `weird_board_config::configure()` from `build.rs`.
The generated module contains only the resources described by the board.
See [custom boards](/hal/board-files/) for environment selection.

## Next

- [Graphics](/rust/graphics/) — Framebuffers, embedded-graphics and presenting frames.
- [I2C and touch](/rust/i2c-touch/) — The I2C driver and the GT911 touch controller.
- [Diretta](/hal/diretta/) — Build an FPGA circuit and upload it over USB-C.
- [D121](/chips/d121/) — Peripherals, PSRAM, display and flash.

## Status

Rust and Embassy firmware has run on a D121BAV test setup. That
covers GPIO, console UART, timing, PSRAM, RGB display, I2C1 touch and NOR.
SPI1 transfers and the QSPI full-duplex interface still need hardware
validation. ADC accuracy and PWM waveforms are unqualified. See the
[D121 status page](https://github.com/weirdparts/weirdo/blob/main/docs/reference/chips/d121/status.md) and the
[runtime entry notes](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/runtime-entry.md).
