# Arduino

An Arduino sketch has two parts. Put anything you want to do once in
`setup()`, such as making a pin an output. Put the work you want to repeat
in `loop()`, such as checking for a key press.

Edit `src/main.cpp` in any text editor. Weirdo installs the Arduino build
tools and connects your sketch to the board's Rust drivers. You can follow
the [Chiare blink project](https://docs.weirdware.net/boards/chiare/)
without installing the Arduino IDE.

> [!CAUTION]
> [Chiare](https://docs.weirdware.net/boards/chiare/), Diretta and custom CH32X035 and D121 boards support
> an experimental subset of the Arduino API. Aria has no Arduino runtime.

## Diretta

Run `weirdo init sketch --board diretta --runtime arduino`, enter the
`sketch` folder and use `weirdo flash`. The sketch blinks D2 and echoes USB
serial input. Use `LED_BUILTIN` for D2. To use IO7, add `p1 = "IO7"` beside
`p0 = "IO18"` in the `lights` circuit and call `pinMode(7, OUTPUT)`.

`Serial1`, `SPI`, `Wire`, `CAN`, `analogWrite`, `analogRead` and
`attachInterrupt` each work with a core that you add to `weird.toml`. See the
[list of cores](https://docs.weirdware.net/hal/ag32/#in-arduino-and-micropython).
The circuit chooses the pins of a bus, so sketches don't call `setPins`.

`CAN` follows [Arduino's CAN interface](https://docs.arduino.cc/learn/communication/can/).
`CAN.loopback(true)` also receives the frames that the board sends, and needs no
second device. A transceiver, or a wire between the two pins, must return them.

The storage, touch and power examples below apply to other chips.

## Create a project

```sh
weirdo init my-sketch --board chiare --runtime arduino
cd my-sketch
weirdo sync
weirdo build
```

The D121 template prints a line through `Serial` once a second using
`delay()`. The CH32 template echoes USB serial input and blinks the board's
`status_led` pin when the board names one.

On [Chiare](https://docs.weirdware.net/boards/chiare/), `LED_BUILTIN`
selects D1 on PB12. The preset includes the USB and BOOT settings.

For your own board, replace `--board chiare` with `--custom --chip CHIP`.
Choose `ch32x035g8u6`, `ch32x035c8t6`, `d121bav` or `d121bbv` and check
`boards/custom.toml` against the schematic.

## Load the sketch

**Custom D121**

Close other monitors, remove any recovery SD card and
[enter the ROM loader](chips/d121/flash-and-recovery.md#before-you-start).

```sh
weirdo --port /dev/cu.usbserial-110 run --initiate
```

`run` builds the sketch, checks its board identity and memory layout, and
builds the SRAM loader. It then uploads both stages and opens the terminal. The
loader checks the application's checksum before it hands over control. Neither
stage writes flash, so a reset or power loss boots whatever is installed in
flash. To run an
existing build, pass `target/weirdo/prototype/application.wapp`.

To install the sketch persistently, use an environment with
`boot = "d121-spi-nor"`, a recovery button and explicit partitions.
The command below assumes you named that environment `flash`.

```sh
weirdo --env flash --port /dev/cu.usbserial-110 flash --initiate
```

After `Flash verified`, tap RESET without BOOT and connect with
`weirdo monitor`. See [memory and storage](#memory-and-storage) for the layout.

**Chiare or custom CH32X035**

Confirm [ROM entry and recovery](chips/ch32x035/usb-and-recovery.md) and
check that the application partition can be overwritten before flashing.

```sh
weirdo flash
weirdo monitor
```

`flash` asks the running firmware to enter the ROM loader, then writes the
sketch to internal flash. `Serial` is the USB CDC console. The runtime starts
USB before C++ constructors and `setup()`, so 1200-baud entry into the ROM
loader keeps working while the sketch runs. A panic or CPU trap resets the
chip. The third consecutive crash enters the ROM loader so you can reflash
it.

## Project configuration

This example uses custom D121 wiring. Enable `display` or `touch` only
after adding the corresponding board resources. For a console use `features = []`.

```toml
schema = 1
default_env = "prototype"

[toolchain]
version = "2026.10.31"

[env.prototype]
board = "boards/custom.toml"
framework = "arduino"
experimental = true
executor = "none"
boot = "d121-rom-sram"
source_dir = "src"
features = ["display", "touch"]
```

| Field | Meaning |
| --- | --- |
| `framework` | `arduino`. Defaults to `rust` when omitted |
| `experimental` | Must be `true` for Arduino and MicroPython |
| `executor` | `none`, because Arduino is synchronous |
| `boot` | `d121-rom-sram` for RAM runs, `d121-spi-nor` for persistent D121 boot, `ch32-internal-flash` on CH32X035, `ag32-usb` on Diretta |
| `source_dir` | Sketch directory, default `src`. Must be inside the project |
| `features` | D121: `display` and `touch`, independently. Each installs only its own board resources. `[]` gives a console-only program |

Weirdo copies source files into an isolated build directory and rejects
symlinks. CH32 projects pin toolchain `2026.11.02`.

### Sketch layout

Arduino CLI handles the sketch in its
native sketch layout. It generates `.ino` prototypes, discovers libraries and
compiles. Files directly in `source_dir` are sketch files. Arduino CLI compiles
a nested `src/` directory recursively. A C++ project can keep `main.cpp` with
`setup()` and `loop()`.

On Diretta, `F_CPU` comes from the system clock of the configured fabric.
On other boards it requires an explicit `clocks.cpu_hz`.
Inherited clock settings do not give a reliable compile-time frequency.

## What the core provides

Every board has `Serial`, upstream `Print`, `Stream` and `String`, digital GPIO,
`millis`, `micros`, `delay`, `delayMicroseconds` and `yield`. `Serial` owns the
board's configured console at its configured baud. `weirdLastError()` reports
errors from Wiring calls that have no return value.

The `Weird` library adds explicit adapters that return a status. `Weird.h` is
an optional umbrella header that includes all of them.

| Header | Provides |
| --- | --- |
| `weird/Display.h` | `weird::Display`: `begin(index)`, `width`, `height`, `clear`, `fillRect`, `blitRgb565`, `present`, `end` |
| `weird/Touch.h` | `weird::Touch`: `begin(index)`, `read()` for a report of up to five contacts, `end` |
| `weird/Time.h` | `weird::time::sleepMs` |
| `weird/Pin.h`, `weird/Uart.h`, `weird/I2c.h`, `weird/SoftSpi.h` | Explicit GPIO, UART, I2C and software SPI owners |
| `weird/Storage.h` | Partition-limited flash access |
| `weird/Watchdog.h` | `weird::Watchdog`, plus `weird::reset()` and `weird::resetFlags()` |
| `weird/UsbHid.h`, `Keyboard.h`, `Mouse.h`, `MIDIUSB.h`, `weird/UsbPd.h` | CH32X035 only. USB HID, MIDI and the USB-PD sink |
| `weird/Pioc.h`, `weird/OpAmp.h`, `weird/Comparator.h`, `weird/TouchKey.h` | CH32X035 only. PIOC programs and the analog front end |

`Display` and `Touch` claim separate device handles with `begin(index)`. The
index defaults to 0. Neither class can be copied. `end()` releases the claim,
and so does a local object's destructor. Rust keeps the hardware and scanout
buffers when a claim closes, so another object can reopen the device safely.

[CH32X035](../src/content/docs/chips/ch32x035.md) describes the CH32-only headers. Including one
is a compile error when the board does not configure the feature.

## D121 API

### Pins and ownership

D121 pin numbers are logical chip pads, numbered `bank * 32 + number`, with
A=0, B=1, C=2, D=3 and E=4. PA8 is 8 and PB9 is 41. These numbers are not
connector positions. Package bonding and PCB wiring decide which pads you can
reach. The console, flash, display and touch owners keep their pads reserved.

The global `Wire` and `SPI` stay unbound until you select their pins, so they
never claim the touch bus or the flash controller on their own. Select pins
before `begin()`:

```cpp
#include <Wire.h>
#include <SPI.h>

void setup() {
    Wire.setPins(8, 9);      // I2C0: PA8 SCL, PA9 SDA
    Wire.begin();
    Wire.setClock(400000);

    SPI.setPins(41, 40, 39); // SPI1: PB9 SCK, PB8 MOSI, PB7 MISO
    SPI.begin();
}
void loop() {}
```

These are chip routes, not guaranteed connectors on a particular board. Check
`Wire.lastError()` and `SPI.lastError()` after setup. An unavailable pin
returns `WEIRD_BUSY`. The constructors `TwoWire(index, scl, sda)` and
`WeirdSPI(index, sck, mosi, miso)` create explicit objects. These owners cannot
be copied, and `end()` releases their controller and pins.

### Supported operations

| API | D121 behavior |
| --- | --- |
| `Wire` | Seven-bit controller at 100 or 400 kHz. 256-byte TX and RX buffers. Repeated-start segments to the same address. Address-only probes with STOP. Bounded timeouts |
| `SPI` | SPI1, full duplex, 8-bit words, modes 0 to 3, both bit orders. Byte, 16-bit and buffered transfers. Explicit transactions. You drive chip select |
| `String` | Upstream ArduinoCore-API: integer and float conversion, search, mutation and concatenation |
| `analogRead` | PA0 to PA5, native 12-bit counts. The default Arduino result is 10 bits. Nominal internal 2.5 V reference, with no calibrated voltage guarantee |
| `analogWrite` | Hardware PWM at 1 kHz on routed pads, default 8-bit input. Digital threshold fallback on valid pads without PWM |
| Resolution | `analogReadResolution` and `analogWriteResolution` accept 1 to 16 bits. Scaling cannot add ADC accuracy or PWM timer precision |
| Interrupts | `attachInterrupt`, `attachInterruptParam`, `detachInterrupt`, `interrupts`, `noInterrupts`. Rising, falling and change, and high and low level triggers |

### Wire

`Wire.endTransmission()` returns the Arduino codes: 1 for buffer overflow, 2
for address NACK, 3 for data NACK, 4 for other errors and 5 for timeout. D121
does not support empty probes with `stop=false`, target (slave) mode or bus
recovery.

The D121 controller cannot send an address without data. STOP-terminated
probes therefore use upstream `bitbang-hal-ng` over the same owned pads. SCL
stretching is bounded. Normal data transfers use the hardware controller.
Finish a held sequence, or call `end()`, before you abandon it.

### SPI

Clocks round down to a supported divider. `usingInterrupt` masks global
interrupts during a transaction, and `endTransaction` restores the previous
state. ISR code must not start a nested transaction. SPI1 routes are
PB4/PB5/PB1 or PB9/PB8/PB7, in SCK/MOSI/MISO order. The first route conflicts
with NOR flash if those pins are already assigned to it.

### PWM

Each of the two counters has one owner. The owner holds one selected A or B
output, so claiming the other output of the same counter returns busy.

| Counter | Routes |
| --- | --- |
| PWM0 | PC4, PC5, PD6, PD7, PD25, PE13 |
| PWM1 | PC6, PC7, PD8, PD26, PD27, PE12 |

Board-reserved pads stay unavailable. Switching a pad back to digital GPIO
releases its analog or PWM owner. Only `analogReference(DEFAULT)` is supported.

### Interrupts

GPIO callbacks run in interrupt context. Keep them short, use `volatile` for
values shared with sketch code, and protect multi-step accesses with an
interrupt mask. Do not allocate, print, delay or re-enable interrupts in an
ISR. A level-triggered handler must clear its asserted source. Closing the pin
or changing its mode detaches the handler. An ISR that calls the shared C ABI
while another call is active gets `WEIRD_BUSY` instead of blocking.

### Drawing and reset services

`weird::Display::blitRgb565(data, bytes, x, y, width, height, stride)` copies a
little-endian RGB565 tile into the owned back buffer. Stride is in pixels. The
call checks the source length, clips the destination and keeps no pointer, so
you can reuse the source as soon as it returns. Call `present()` to show the
result.

`weird::Watchdog`, from `weird/Watchdog.h`, owns the D121 watchdog. `begin(ms)`
accepts 1 to 60000 milliseconds, default 5000, and returns a status. `feed()`
restarts the interval. Destroying the object releases ownership but leaves the
counter running. `weird::reset()` requests a hardware reset, and
`weird::resetFlags()` reads the raw D121 reset flags. Close storage before you
reset. Watchdog timing uses the nominal 32000 Hz input derived from OSC24M /
750, so accuracy follows that oscillator.

## Files and directories

Include `LittleFS.h` and construct a `LittleFSFS` owner. It implements `fs::FS`
on the configured filesystem partition through the shared Rust NOR driver.
There is no global filesystem object. Libraries that accept `fs::FS &`, `File`,
`Stream` or `Print` can use this adapter.

```cpp
#include <LittleFS.h>

LittleFSFS files;

void setup() {
    if (!files.begin()) return;
    File log = files.open("/events.txt", FILE_APPEND);
    if (!log || log.println("started") != 9 || !log.sync()) return;
    log.close();
    files.end();
}
void loop() {}
```

Configure `flash.filesystem` in the selected `weird.toml` environment. RAM
environments that use an installed volume need it too. Its offset and size
must match that volume. Without a configured partition, `begin()` fails. It
never falls back to whole-chip access. The Arduino and MicroPython adapters
build the same pinned upstream LittleFS2 sources, so both can open the same
volume, one at a time.

| Operation | Behavior |
| --- | --- |
| `begin()` / `end()` | `begin()` mounts an existing volume. `end()` flushes and closes files, unmounts and releases ownership |
| `format()` | Replace all files. Only allowed while this owner is unmounted |
| `open(path, mode)` | Absolute paths. Modes `r`, `w`, `a`, optionally with `+` and `b`. Read-only opens can open directories |
| `FILE_READ`, `FILE_WRITE`, `FILE_APPEND` | String modes `r`, `w`, `a`. `FILE_WRITE` truncates, unlike the numeric SD library flag |
| `File` | `Print` and `Stream`, buffered `read` and `write`, `readBytes`, `readString`, `readStringUntil`, `peek`, `available`, `seek`, `position`, `size`, `truncate`, `sync`, `flush`, `close` |
| Directories | `isDirectory`, `name`, `path`, `openNextFile`, `rewindDirectory`, `mkdir`, `rmdir` |
| Filesystem | `exists`, `remove`, `rename`, `totalBytes`, `usedBytes` |

`begin()` leaves unrecognized or damaged storage unchanged and releases its
claim on failure. It never formats automatically. `format()` is destructive and
does not mount afterwards. Create parent directories before you create files
in them. `remove()` takes files, and `rmdir()` takes empty directories. Directory
iteration skips `.` and `..` and opens children read-only.

A `File` copy shares the open cursor. `close()` closes every copy, and
destroying the last copy closes the file. `end()`, or destroying the filesystem
owner, closes all files and invalidates outstanding `File` objects, including
across remounts. Only one owner can claim the configured partition.
Filesystem methods are not ISR-safe, so serialize calls in sketch code.

Check `File::sync()` before you treat a write as committed. `flush()` follows
the void Arduino API and sets `getWriteError()` on failure. `close()` stores
its result in `File::lastError()`. `end()` returns false if flushing or closing
fails. `FS::lastError()` and `File::lastError()` return zero or a negative
LittleFS error. `-16` means a conflicting owner, and `-19` means unavailable
storage. Check `FS::lastError()` after a failed `open()`. An invalid `File`
tests false.

The adapter allocates checked, fallible file state and 128-byte caches from the
Arduino heap. LittleFS itself uses caller-provided buffers. `usedBytes()`
reports allocated blocks, including metadata, not the sum of file lengths.
Modification timestamps, SD/FAT, C `fopen` integration and vendor-specific FS
extensions are not supported. Arduino writes preserve existing MicroPython
timestamp attributes but do not update them.

## CH32X035 API

The same core runs on CH32X035, with `Serial` on USB CDC. The runtime drops
output while no terminal is open, so a sketch never waits for a host. Pins use
`port * 32 + pin`, so PA10 is 10 and PB3 is 35. Each pin role named in the
board definition is available as `WEIRD_PIN_ROLE` and
`WEIRD_PIN_ROLE_ACTIVE_HIGH`, for example `WEIRD_PIN_STATUS_LED`.

| API | CH32X035 behavior |
| --- | --- |
| GPIO and timing | All pins not reserved for USB, SWD or RST: 23 on QFN28, 41 on LQFP48, 42 with PA21 as GPIO |
| `analogRead` | 12-bit ADC1 with a VDD reference, on PA0 to PA7, PB0, PB1, and on QFN28 also PC0 and PC3 |
| `analogWrite` | 1 kHz TIM1, TIM2 or TIM3 PWM on its routes. Other pins fall back to digital |
| `attachInterrupt` | `RISING`, `FALLING`, `CHANGE`. `LOW` and `HIGH` return `WEIRD_NOT_SUPPORTED`. One port per pin number. PA1 and PB1, for example, share line 1. LQFP48 adds PA16 to PA23 |
| `weird::Uart` | `begin(n, tx, rx, baud)` for USART1 to USART4 on their routes |
| `weird::Storage`, `LittleFSFS` | The `flash.filesystem` partition, 256-byte blocks |
| `Wire` | LQFP48: I2C1 at 100 or 400 kHz, controller and `begin(address)` target. QFN28: a compile error |
| `SPI` | LQFP48: SPI1, modes 0 to 3, DMA for buffers of 16 bytes or more. QFN28: returns `WEIRD_NOT_SUPPORTED` |

Flash is the main limit. The chip has 62 KiB in total. Weirdo links only the
C ABI groups a sketch calls. Chiare reserves 60 KiB for the sketch and
2 KiB for data. Custom Arduino projects start with 28 KiB on QFN28 or
40 KiB on LQFP48. Check the
[flash budget](../src/content/docs/chips/ch32x035/flash-budget.md) before adding LittleFS.
Static RAM is about 4.5 KiB,
plus a 4 KiB
stack and a 4 KiB heap when the sketch allocates. See
[CH32X035](../src/content/docs/chips/ch32x035.md) for routes, the flash budget and test status.

## Memory and storage

On the D121, Arduino reserves a 64 KiB heap in PSRAM with `embedded-alloc`.
`malloc`, `calloc`, `realloc`, `free`, `new` and `delete` share it. A failed C
allocation returns null, and a failed `realloc` keeps the original allocation.
Exceptions are disabled, so ordinary C++ `new` traps when the heap runs out.
Check `String` allocation results before you rely on them.

A D121 design with a verified 16 MiB SPI NOR can use this example layout.

| Region | Offset | Size |
| --- | --- | --- |
| First-stage loader | Primary ROM boot slot at `0` | Up to 128 KiB |
| Application | `0x40000` | `0x200000` |
| Filesystem | `0x240000` | `0xdc0000` |

The first stage runs in internal SRAM during boot and checks BOOT before PSRAM
training or runtime startup. It then loads the application from NOR into
PSRAM and verifies it. A missing or corrupt application returns to the ROM
downloader. Programming preserves the reserved region and the secondary ROM
slot. This is a new layout, not the factory resource layout. Updates are not
atomic and have no rollback. An interrupted first-stage update may need
[SD recovery](chips/d121/flash-and-recovery.md).

## Limits

- No C++ exceptions, RTTI, C++ standard library, or nothrow and aligned
  allocation API.
- No Arduino IDE board package and no native project import or export.
- On D121: no USB Arduino transport and no RTC.
- Numeric parsing uses pinned newlib routines, and floating-point formatting
  uses Rust core.
- Libraries must use the APIs listed here and select their bus pins explicitly.
  See [Arduino libraries](arduino/libraries.md).
- New peripheral adapters need a firmware rebuild.

## Status

| Area | Evidence from D121BAV testing |
| --- | --- |
| Multitouch example | Passed RAM, persistent RESET, cold boot and BOOT recovery checks |
| `Wire` | Transfers at 100 and 400 kHz against the onboard touch controller |
| ADC | Conversion completion tested; accuracy unqualified |
| PWM | Configuration tested; waveform unqualified |
| GPIO interrupts | Touch-triggered callbacks tested |
| SPI | Adapter implemented; electrical operation unqualified |
| File/FS | Host tests cover interchange, file preservation and ownership. A D121BAV RAM probe passed multi-block read and write, directory, ownership and remount checks at 396 MHz. MicroPython read its saved file after a hardware reset, and existing files stayed intact. The persistent Arduino filesystem example has build coverage only |
| Watchdog and reset | Feeding, expiry and direct reset passed, returning to installed firmware |
| Libraries | Adafruit GFX 1.13.0 and CRC32 2.0.0 built against the owned display and touch adapters. CRC32, GFX drawing and responsive multitouch passed using fast-line overrides and per-buffer partial redraws at 396 MHz |

On CH32X035, `Serial` echo, ROM loader entry, UART, ADC, PWM, pin interrupts
and raw flash storage have run on QFN28 test hardware. LittleFS has run on
LQFP48. Wired `Wire` and `SPI` checks on LQFP48 remain open.

Records:
[runtime parity](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/validation/runtime-parity-2026-10-31.md),
[runtime expansion](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/validation/runtime-expansion-2026-10-31.md),
[Arduino compatibility](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/validation/arduino-compatibility-2026-10-31.md),
[Arduino filesystem](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/validation/arduino-filesystem-2026-11-02.md),
[watchdog clock](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/validation/watchdog-clock-2026-11-01.md).
