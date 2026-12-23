---
title: "Board files and environments"
---

Two boards can use the same chip and have their LEDs connected to different
pins. A board file lets you describe that difference once. Your code can
then refer to `status_led` on either board.

- The file in `boards/` names the chip and describes the wiring.
- `weird.toml` selects the board file, the language and how the program starts.

Choose `--board chiare` for [Chiare](/boards/chiare/) or `--board diretta`
for [Diretta](/hal/diretta/). Both include the board wiring. Weirdo
can't build for [Aria](/boards/aria/) yet because it doesn't support
the CH572D chip.

## Start a project

For a custom board, choose **one** command for the chip on your PCB. Each creates a project
with a minimal `boards/custom.toml`.

```sh
weirdo init qfn28 --custom --chip ch32x035g8u6 --runtime rust
weirdo init lqfp48 --custom --chip ch32x035c8t6 --runtime arduino
weirdo init fabric --custom --chip ag32vf303kcu6 --runtime rust
weirdo init panel-4m --custom --chip d121bav --runtime embassy
weirdo init panel-8m --custom --chip d121bbv --runtime embassy
```

Change into the new directory and compare the generated file to your
schematic. See [CH32X035](#ch32x035-boards), [AG32](#ag32-boards) or
[D121](#d121-wiring) for wiring and boot settings. Then check the definition,
inspect the resolved environment and build without connecting a board.

```sh
weirdo board check boards/custom.toml
weirdo board config
weirdo sync
weirdo build
```

In a terminal you can also run `weirdo init my-app`, choose “Custom board”
and follow the prompts. For a new AG32 design based on Diretta, copy its
definition and adjust the LED wiring as needed.

```sh
weirdo init revision-b --custom --from diretta --runtime rust
```

`--board` and `--from` also accept local board files. `init` resolves
inheritance into an editable snapshot under `boards/`, so the project does not
depend on the original file or on later catalog changes. A custom definition
goes in `boards/custom.toml` and a named board in `boards/BOARD-ID.toml`. With
`--from`, `--chip` must match the copied board.

Without a terminal, specify the runtime and either a chip or a source
board. The parent directory must exist. `init` never replaces an existing
file, directory or symlink.

A generated Rust application vendors the bundled SDK under `vendor/weird-hal`
and uses relative Cargo paths. You can move the project to another directory or
machine. The first build creates `Cargo.lock`, and later builds use `--locked`.

## Board definitions

For example, save this D121BAV definition as `boards/base.toml`. The
optional USB IDs identify the adapter type. Change or remove them if
your adapter differs.

```toml
schema = 1
id = "my-board"
chip = "d121bav"

[console]
peripheral = "uart2"
tx = "PA4"
rx = "PA5"
baud = 115200

[upload]
reset = "manual-boot-reset"
# Optional adapter hints
vid = 0x1a86
pid = 0x7523
```

The `init` scaffold for a minimal D121 board puts its console on the ROM's
UART0 route, PA0 TX and PA1 RX. Change it to match your wiring.

### Inheritance

To derive a second revision from `boards/base.toml`, put this in
`boards/custom.toml`. The child drops the adapter hints and switches
back to UART0.

```toml
extends = "base.toml"
remove = ["upload.vid", "upload.pid"]
id = "my-panel-revision-b"

[console]
peripheral = "uart0"
tx = "PA0"
rx = "PA1"

[pins]
status_led = { pin = "PE14", active_high = true }
```

`extends` takes a string or an array. Parents merge left to right, then the
child merges on top. Tables merge recursively. Arrays and scalars replace.
`remove` deletes inherited dotted paths before the child merges, and fails if a
path is absent. Parent paths in a board file resolve relative to that file.

Weirdo rejects cycles, inheritance deeper than 32, unknown fields, unsupported
routes, out-of-range pins and duplicate pin assignments. These checks work on
logical pins. They cannot tell whether a pin is bonded in the package or wired
on the PCB. Check that against the schematic.

## Project environments

This D121 Rust example uses the same board file in two environments.
Keep your generated `[toolchain]` section. The production environment
requires [NOR flash](#nor-flash) and a [recovery button](#recovery-button)
in the board definition.

```toml
schema = 1
default_env = "development"

[toolchain]
version = "2026.10.31"

[env.base]
board = "boards/custom.toml"
executor = "embassy"
boot = "d121-rom-sram"
manifest_path = "Cargo.toml"
bin = "app"
features = []

[env.base.memory]
stack_size = 4096
heap_size = 256

[env.development]
extends = "base"
[env.development.upload]
port = "/dev/cu.usbserial-110"

[env.production]
extends = "base"
boot = "d121-spi-nor"
[env.production.board_overrides.console]
baud = 57600
```

`weirdo build --env production` selects the fully resolved `production`
environment. Environment parents use names from `[env]`, with the same merge
and `remove` rules as boards. `board_overrides` merges into the resolved board
before validation. Application, board and linker paths are relative to
`weird.toml`. Inheritance does not change that base directory. `--board`
replaces the board selection, and environment overrides still apply. `--port`
replaces the adapter selection.

Each environment builds into its own `target/weirdo/NAME/` directory. With
several environments and no `default_env`, weirdo requires `--env`. Put the board,
application and connection settings under the named environment.

## D121 wiring

Set `chip = "d121bav"` for 4 MiB of packaged PSRAM or `chip = "d121bbv"` for
8 MiB. Use the ID that matches the part marking. Both generated Rust
templates start with a UART console and print once per second without
initializing PSRAM or display hardware. The minimal board file for a
D121BBV looks like this.

```toml
schema = 1
id = "panel-8m"
chip = "d121bbv"

[upload]
reset = "manual-boot-reset"

[console]
peripheral = "uart0"
tx = "PA0"
rx = "PA1"
baud = 115200
```

If your application console uses UART0, enter the board's ROM download
mode and run
`weirdo --port PORT run --initiate`, replacing `PORT` with the UART0
adapter path. See [flash and recovery](https://github.com/weirdparts/weirdo/blob/main/docs/reference/chips/d121/flash-and-recovery.md)
before moving to a persistent image.

### Console and I2C

In Rust, call `board::init()` and pass `p.console` to `board::console`,
whatever UART you selected. `board::console` returns a `board::Console`.
`p.touch_bus` works the same way for the configured touch I2C instance. The
other UART and I2C tokens stay available under their numbered names. Switching
either instance needs no source change in the supplied applications.

| Peripheral | Routes |
| --- | --- |
| UART0 | PA0/PA1 |
| UART1 | PA2/PA3 |
| UART2 | PA4/PA5 |
| UART3 | PB10/PB11 |
| I2C0 | PA0/PA1 or PA8/PA9 |
| I2C1 | PA2/PA3, PC4/PC5, PD2/PD3 or PD4/PD5 |

A bus declaration contains `scl`, `sda` and `frequency_hz = 100000`.
Board-declared buses require 100 kHz for now. The HAL also supports 400 kHz
through `try_new_with_frequency` and `set_frequency`. Arduino and MicroPython
let you choose the rate at runtime.

`board::buses::i2c0` and `i2c1` construct declared buses. Touch takes its own
bus, so do not acquire that bus separately. Each named pin generates an
uppercase `(Port, number)` constant and an `_ACTIVE_HIGH` polarity constant.
The pin stays unconfigured until the application takes its token and chooses a
mode.

### Display

Display routes are `rgb565-high` on PD0 to PD15 and PD24 to PD27, `rgb565-low`
on PD8 to PD27, and `rgb888` on PD0 to PD27. Framebuffer storage stays RGB565.
The board definition sets timing, stride, polarity, clock phase and backlight
wiring. Backlight `set_high` means on, even with an active-low pin. Before it
enables scanout, the HAL checks that it can generate the exact pixel clock.

`stride_words` must be a multiple of 32, so each RGB565 row is 64-byte aligned.
The driver checks this when it opens the display. Before you run a resized
profile, replace the inherited panel timing and pixel clock with your panel's
values. See [display](/chips/d121/display/).

### Touch

GT911 uses a declared I2C bus, a reset pin, an interrupt pin and address `0x5d`
or `0x14`. The reset sequence selects the address. Check the controller's stored
coordinate range against the display before mapping touches to pixels.

Touch coordinate bounds do not depend on display ownership. A touch-only board
declares both `width` and `height` in `[touch]`, along with its bus, address
and control pins. Existing panel boards may omit both and use their display
dimensions. Weirdo rejects a definition that declares only one, or a zero. These
fields describe wiring and coordinates. Runtime features decide which
peripherals get initialized. See [I2C and touch](/rust/i2c-touch/).

### NOR flash

```toml
[nor]
route = "qspi0-pb0-pb5"
device = "p25q128"
```

This profile reserves PB0 to PB5. The D121 QSPI transport is separate from
the `weird-nor` driver, which does not depend on the processor. The driver
implements `embedded-storage` and requires JEDEC ID `85 20 18` plus matching
SFDP geometry. Other NOR chips need a qualified device profile. A matching
capacity byte alone is not enough. See [flash and recovery](https://github.com/weirdparts/weirdo/blob/main/docs/reference/chips/d121/flash-and-recovery.md).

### Recovery button

Persistent D121 builds (`boot = "d121-spi-nor"`) require an early recovery
button. Use the pin and polarity from your schematic.

```toml
[boot_button]
pin = "PA0"
active_high = false
```

The generated startup hook samples the pin with the opposite pull for 500
microseconds, before peripheral initialization. It then restores the pin's
inherited mux, so an application peripheral can reuse the pin afterwards. In this
example PA0 doubles as UART0 TX. If the button is pressed, the hook enters
the vendor ROM loader before `main`, clock changes or PSRAM training.

A BOOT label on a PCB does not mean the board has a hardware ROM strap.
Persistent boot currently requires this button strategy. Any other recovery strategy needs its own
implementation.

### Clocks and PSRAM

```toml
# Board file
[clocks]
cpu_hz = 396000000

[psram]
max_clock_hz = 96000000

# Two 480x272 RGB565 buffers. Offsets and sizes are bytes.
[psram.regions.frame_front]
offset = 0
size = 261120
[psram.regions.frame_back]
offset = 261120
size = 261120
[psram.regions.assets]
offset = 522240
size = 1048576
```

Without `cpu_hz`, the ROM's clock setup stays in place. Exact CPU plans from
24 to 400 MHz use PLL_INT0 and its divider. The oscillator stays at 24 MHz, and
the UART, peripheral and PSRAM PLLs do not change. With `cpu_hz` set,
`p.configured_clocks` holds the configured owner. Without it, `p.clocks` holds
the configurable token.

`board::psram(p.psram, progress)` initializes, trains and clears the packaged
PSRAM under the HAL SRAM runtime. It checks that startup has set up SRAM
execution and stopped inherited DMA. Foreign runtimes use the chip driver's
unsafe API and provide their own residency guarantees. The driver picks the
fastest available OPI rate at or below `max_clock_hz`, within its qualified 50
to 100 MHz profile. It rejects inherited clock states that cannot supply that
range. It never silently raises the requested limit.

D121BAV has 4 MiB of PSRAM and D121BBV has 8 MiB. Region offsets and sizes must
be multiples of 64. Regions must not overlap and must fit the physical
capacity. `board::memory_regions(memory)` consumes the initialized owner. It
returns named, disjoint `Region` owners, plus `remaining` after the last
region. Gaps stay reserved. Regions cannot be cloned. Nothing installs an
allocator or an early PSRAM stack.

You can reserve `frame_front` and `frame_back` for display buffers. Both must
fit the configured stride and height. With no declared regions,
`board::display_memory(memory)` splits two buffers from the start of PSRAM. If
your application needs other named regions, use `memory_regions` directly. The
display helper drops the other named owners and does not reclaim their memory.
See [PSRAM](/chips/d121/psram/).

### SRAM layout and custom linker scripts

Rust applications and the Arduino and MicroPython first-stage loaders share
one SRAM boot contract for ROM upload and persistent NOR boot.

- AIC header at `0x30043000`, entry at `0x30043100`.
- SRAM ends at `0x30048000`. The first 12 KiB stay reserved for the ROM.
- The stack is 4 to 16 KiB, aligned to 16 bytes, growing down from the end of
  SRAM.
- The heap reserves aligned SRAM after BSS, zero bytes by default. An
  allocator is optional. Application code can add one using `__heap_start` and
  `__heap_end`.

Export a starting script, then select it in an environment.

```sh
weirdo board linker memory.x
```

```toml
[env.custom]
extends = "development"
linker_script = "memory.x"
```

The build helper appends assertions for the entry, stack, heap, BSS and AIC
padding. Keep the runtime symbols and `KEEP(*(.weirdo.board))` from the
exported script. The packer runs its own checks on ELF load segments, entry,
BSS bounds and image padding. Custom sections cannot expand physical RAM or
move the boot entry.

`INCLUDE "relative/path.x"` works on its own line. Included files resolve
relative to the including file. Cargo watches them, and the build helper
flattens them before hashing. An include cycle fails the build. The resolved
script contents are part of the image identity.

After this first stage, Arduino and MicroPython projects use a separate checked
PSRAM application format. `board linker` refuses to export a script for them.

### Arduino and MicroPython on a custom D121 board

Put the definition in `boards/my-board.toml`, then select it in `weird.toml`.

```toml
schema = 1
default_env = "custom"

[toolchain]
version = "2026.10.31"

[env.custom]
board = "boards/my-board.toml"
framework = "micropython" # or "arduino"
experimental = true
executor = "none"
source_dir = "src"
features = []
```

Start with a console-only `src/main.py`, such as `print("hello")`, or a
`src/main.cpp` that defines `setup()` and `loop()`. Enable the `display` or
`touch` feature only after you add its definition to the board. Weirdo rejects
a missing capability definition before compilation. Weirdo selects the chip
feature, PSRAM capacity, console and MicroPython identity from the resolved
configuration. The linked application must leave room for its heap, its stack
and any selected framebuffers. `[env.custom.memory]` describes the SRAM first
stage. It does not change the fixed second-stage stack or VM heap.

```sh
weirdo board check boards/my-board.toml
weirdo sync
weirdo build
weirdo --port DOWNLOAD_PORT run --initiate --no-monitor
weirdo --port CONSOLE_PORT monitor
```

ROM entry and the RAM loader always use UART0 PA0/PA1 at 115200 baud. Your
application console may use another supported UART and baud. In that case,
use two adapters. Upload with `--no-monitor`, then open `monitor` on the
console's adapter. When the console is also UART0, `run` switches to the configured baud
and opens the terminal itself.

Custom definitions must use the existing D121 drivers and pin routes. These
runtimes do not support named PSRAM reservations or custom application linker
scripts. Persistent profiles need a supported NOR definition, explicit
`flash.application` and `flash.filesystem` partitions, and the board's verified
BOOT recovery configuration.

## CH32X035 boards

Both templates use USB CDC and reserve the debug pins for SWD recovery.
Select the exact chip so that the build checks its available pins.

### CH32X035G8U6 (QFN28)

For [Chiare](/boards/chiare/), including LOGICA V1, use the preset.

```sh
weirdo init chiare-led --board chiare --runtime arduino
```

The generated `boards/chiare.toml` defines D1 on PB12, BOOT on PC17 and
the USB console. If you're designing a board with similar wiring,
start from an editable copy and check each pin against your schematic.

```sh
weirdo init my-board --custom --from chiare --runtime rust
```

The QFN28 has no usable I2C1 route. Rust SPI1 can use PA5, PA7 and PA6.
Arduino `Wire` and `SPI` are unavailable on QFN28. There is no PA21 reset
pin on this package.

### CH32X035C8T6 (LQFP48)

The C8T6 project uses `chip = "ch32x035c8t6"`. Leave the generated USB
and recovery settings in place if they match your PCB. For an LQFP48
design with I2C1 on PA10/PA11 and SPI1 on PA5/PA7/PA6, add these tables to
`boards/custom.toml`.

```toml
[buses.i2c1]
scl = "PA10"
sda = "PA11"
frequency_hz = 100000

[spi.spi1]
sck = "PA5"
mosi = "PA7"
miso = "PA6"
```

Arduino can use these routes through `Wire` and `SPI`. Check the
[pins and buses](/chips/ch32x035/pins-and-buses/) table for alternatives.
Treat PA21 as reserved for reset unless your
[option bytes](/chips/ch32x035/option-bytes/) and board file both select GPIO.

### USB and recovery

Set `[usb] supply_mv` to the MCU's actual supply, 3300 or 5000. It selects the
USB PHY voltage mode and D+ pull-up. It does not set the voltage on the
connector. The `1209:0001` pair is a pid.codes test identity for development.
Use allocated IDs for a shipping device. Chiare uses `16d0:1600` and
Diretta uses `16d0:1601`. Use your own pair for a custom product.

`[upload]` tells weirdo how to find
the firmware already on the board and ask it to enter the ROM. Its IDs can
therefore differ while you migrate from existing firmware.

Chiare reserves 60 KiB for the application and 2 KiB for storage.
Custom boards start with a 28 KiB application budget. Custom LQFP48
Arduino projects start with 40 KiB. Neither custom layout includes a filesystem.
Check for existing calibration or update partitions before increasing
`size` under `[env.prototype.flash.application]`. See the
[flash budget](/chips/ch32x035/flash-budget/) for more detail.

Before writing internal flash, establish independent SWD access with a
WCH-Link on PC18/PC19. The setting `recovery = "swd"` only records the
intended wiring. USB ISP cannot back up code flash. See
[flashing and recovery](https://github.com/weirdparts/weirdo/blob/main/docs/reference/chips/ch32x035/usb-and-recovery.md) for how to
enter the ROM loader and use `weirdo flash`.

## AG32 boards

Use `--custom --chip ag32vf303kcu6 --runtime rust` for a QFN32 board.
Rust without an executor is the only runtime. Keep the board's console
peripheral set to `none` even if you plan to add a UART core.

```toml
schema = 1
id = "custom-board"
chip = "ag32vf303kcu6"
recovery = "swd"

[upload]
reset = "swd"

[console]
peripheral = "none"
baud = 115200
```

Named GPIO pins can use `IO1`, `IO5`, `IO7`–`IO14`, `IO18`, `IO19`,
`IO26`–`IO29` or `IO31`. Keep JTMS, JTCK and NRST available for the debug
probe. The initial custom `ag32-dap-sram` project runs a diagnostic through SWD
with `weirdo run --no-monitor`.

For a serial console, route UART0 through the fabric in **weird.toml**.
This example assumes a serial adapter wired to U0_TX and U0_RX.

```toml
[env.prototype.fabric.cores.console]
core = "uart0"
pins = { tx = "U0_TX", rx = "U0_RX" }
```

Use `board::init().fabric.console` in Rust and pass the adapter path to
`weirdo --port PORT run`. Check the clock source and pin assignments against
your board. See [Diretta's fabric guide](/hal/ag32/#fabric-cores)
for the core library and custom Verilog.

Diretta ships with a [USB loader](/hal/diretta-usb/). Its USB defaults apply only to the standard Diretta board definition.
Writing a direct SWD flash image replaces that loader.

For persistent programming on your custom AG32 board over SWD, set `boot = "ag32-flash"` under
`[env.prototype]` and use `weirdo flash`. SWD writes the application and any
fabric image. Check BOOT0 is low for power-up from flash and verify cold
boot separately. AG32 uses fixed memory layouts and no custom linker scripts.

## Existing D121 Rust applications

Follow these steps to build an existing application with weirdo.

1. Add `weird-board-config` as a build dependency and call `configure()` from
   `build.rs`.
2. Include `OUT_DIR/board.rs` as the `board` module.
3. Expose exact `d121bav` and `d121bbv` Cargo features that forward to the HAL.
4. Point an environment at it with `manifest_path` and `bin`.

`weirdo` builds with `--no-default-features` plus the selected chip and
application features. Direct Cargo builds find the nearest `weird.toml`. Set
`WEIRDO_ENV` to select an environment. Under weirdo, `WEIRDO_CONFIG`
identifies the exact resolved build input.

### Image identity

Each image carries a fingerprint of the chip, wiring, clocks, memory, boot and
runtime settings, and custom linker contents. Host adapter hints do not change
it. `build`, `run` and firmware `flash` reject mismatched or unmarked images
before opening a port.

The ROM and the flash agent always use UART0 PA0/PA1. With a different
application console, `run` needs `--no-monitor` and a separate `monitor --port`
connection. The monitor defaults to the board's console baud. If several USB
bridges match, pass an explicit port or adapter serial number.

The design borrows project-local boards and environment inheritance from
[PlatformIO custom boards](https://docs.platformio.org/en/stable/platforms/creating_board.html)
and its
[extends](https://docs.platformio.org/en/latest/projectconf/sections/env/options/advanced/extends.html)
option.

## Status

Compile and image checks do not verify wiring, memory training or recovery on a
physical board.

- For D121BAV and D121BBV, review [D121 coverage](https://github.com/weirdparts/weirdo/blob/main/docs/reference/chips/d121/status.md).
  D121BBV has build coverage only.
- For CH32X035, review [package-specific checks](https://github.com/weirdparts/weirdo/blob/main/docs/reference/chips/ch32x035/status.md).
  A result on one PCB doesn't establish recovery or USB behavior on another.
- For AG32, [Diretta's measurements](https://github.com/weirdparts/weirdo/blob/main/docs/reference/boards/diretta.md#what-has-been-measured)
  describe particular fabric designs and probe sessions. Test your own
  routing, clock and boot straps separately.
