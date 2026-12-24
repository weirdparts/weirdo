# MicroPython

MicroPython lets you run Python on the board. You can type a command,
see the result immediately and then save the code in `main.py` to run at
startup. The interactive prompt is called the **REPL**.

Use the `machine` module to work with pins and peripherals. On a board with
a configured screen and touch controller, you can also draw pictures and
read touches. On D121 you can change Python files without rebuilding the firmware.

## Diretta

Run `weirdo init lights --board diretta --runtime micropython`, then
`cd lights` and `weirdo flash`. After three blinks, open `weirdo monitor`
and press Enter. Type `led.on()` or `led.off()`. Use Ctrl-C to stop a loop
and Ctrl-D for a soft reset. The starter creates `led` with
`machine.Pin(18, machine.Pin.OUT)`.

Diretta supports time, garbage collection, the USB REPL and a class in `machine` for
[each core that you add](https://docs.weirdware.net/hal/ag32/#in-arduino-and-micropython)
to `weird.toml`: `Pin`, `UART`, `I2C`, `SPI`, `PWM`, `ADC` and `CAN`. The circuit
chooses the pins of a bus, so leave them out, as in `UART(1, 9600)`. Without its
core, a class raises `ValueError: add a core for this to weird.toml`.

- `UART.write` waits until the port has taken every byte. The port keeps up to 127
  received bytes for `read`.
- `CAN(0, bitrate=500000, loopback=False)` has `send(data, id, *, extframe=False,
  rtr=False)`, `recv()`, which returns `(id, extframe, rtr, data)` or `None`, and
  `errors()`, which returns the receive errors, the transmit errors and whether the
  controller has left the bus. `loopback` needs a transceiver, or a wire between the
  two pins.
- `Pin.irq` takes `IRQ_RISING`, `IRQ_FALLING` or both.

`machine.mem8`, `mem16` and `mem32` reach the registers of
[your own circuit](https://docs.weirdware.net/hal/verilog/#in-arduino-and-micropython).
Save changes in `src/main.py` and flash again. Modules are frozen into the
application. Diretta has no writable Python filesystem.

The rest of this guide covers [custom D121 boards](../src/content/docs/hal/board-files.md#d121-wiring).
D121BAV has hardware coverage and D121BBV has build coverage. Chiare and
Aria have no MicroPython target.

## Create a project

```sh
weirdo init my-app --custom --chip d121bav --runtime micropython
cd my-app
weirdo sync
weirdo build
```

The template's `main.py` prints a greeting and returns, which drops you into
the REPL. The template starts with display and touch disabled. Check
`boards/custom.toml` and your console wiring before loading the image.
Choose `--chip d121bbv` for the dual-channel part.

## Run from RAM

1. Close other serial monitors and remove any recovery SD card.
2. [Enter ROM download mode](chips/d121/flash-and-recovery.md#before-you-start) using your board’s recovery circuit.
3. Load and run:

   ```sh
   weirdo --port /dev/cu.usbserial-110 run --initiate
   ```

Use the port that `weirdo ports` shows. `run` builds the application, checks
its board identity and memory layout, and builds the SRAM loader. It then
uploads both stages and opens the terminal. The loader checks the
application's checksum before it hands over control. If the handoff fails,
enter BOOT/RESET again. Neither stage writes flash, so a reset or power loss
boots whatever is installed. To run an existing build, pass
`target/weirdo/prototype/application.wapp`.

## Install in flash

Configure an environment named `flash` with a BOOT button, `d121-spi-nor`
and [explicit NOR partitions](chips/d121/flash-and-recovery.md). Enter the ROM loader.

```sh
weirdo --env flash --port /dev/cu.usbserial-110 flash --initiate
```

Without an image, `flash` builds the selected project first. To install an
existing build, pass `target/weirdo/flash/application.wapp`. Weirdo
checks the configuration and builds the matching first stage before it
connects. After `Flash verified`, tap RESET without BOOT and run
`weirdo monitor`.

The first stage runs in internal SRAM during boot. It samples BOOT before
memory initialization or Python runs, so holding BOOT across RESET returns to
the ROM loader even if `main.py` hangs. The first stage then loads the
application from NOR into PSRAM and verifies it. A missing or corrupt
application also returns to the ROM loader.

| Region | Offset | Size |
| --- | --- | --- |
| First-stage loader | Primary ROM boot slot at `0` | Up to 128 KiB |
| Application | `0x40000` | `0x200000` |
| Filesystem | `0x240000` | `0xdc0000` |

This is a new layout, not the factory resource layout. Programming preserves
the filesystem, the reserved region and the secondary ROM slot. Updates are
not atomic and have no rollback. An interrupted first-stage update may need
[SD recovery](chips/d121/flash-and-recovery.md).

## Use the REPL

With MicroPython running, open the terminal from the project directory:

```sh
weirdo --port PORT monitor
```

| Key | Effect |
| --- | --- |
| Ctrl-C | Stop the application and reach `>>>`. Also interrupts loops and sleeps |
| Ctrl-D | At the friendly prompt, soft reset, then run `boot.py`, then `main.py` from the filesystem if present, otherwise the frozen application |
| Ctrl-] | Close the terminal |

`monitor` opens a terminal. A receive error can drop the
first input byte after a USB power cycle or serial break. If Ctrl-C does not
respond, press Enter and then Ctrl-C. MicroPython's `mpremote` uses the same
sequence.

If your application created `display` and `touch` at module scope, those
objects still own the devices after Ctrl-C. You can use the existing
display object to change the background.

```python
display.fill(0x001f)  # blue; use 0xf800 for red or 0x07e0 for green
display.show()
```

To construct your own owners at that REPL, call `display.deinit()` and
`touch.deinit()` first.

A raw REPL soft reset mounts storage but skips user startup files, so host
tools such as `weirdo deploy` can run code. Hardware calls finish or time out
before MicroPython raises an interrupt. Exceptions never unwind Rust frames.

## Project configuration

```toml
schema = 1
default_env = "prototype"

[toolchain]
version = "2026.10.31"

[env.prototype]
board = "boards/custom.toml"
framework = "micropython"
experimental = true
executor = "none"
boot = "d121-rom-sram"
source_dir = "src"
features = ["display", "touch"]
```

Set `framework`, because it defaults to `rust`. `experimental = true` is
required, and `executor` is `none`. `source_dir` defaults to `src` and must be
inside the project. Weirdo copies source files into an isolated build
directory and rejects symlinks. Select `display` and `touch` independently, or
use `features = []` for a console-only program. Disabled capabilities
enumerate as empty tuples and cannot be opened.

`build` freezes `src/main.py` and the other Python modules under `src/` into
the firmware. The VM runs `main.py` at startup and after a soft reset.

## Language and runtime

The port includes the compiler, bytecode VM, GC, exceptions, `time`,
`input()`, `micropython.kbd_intr()`, bytearray, memoryview and slicing.
Integers use upstream's arbitrary-precision MPZ implementation. Floating point
and the native and Viper emitters are not available. This profile has a 64 KiB
GC heap and a 16 KiB application stack. MicroPython keeps its own GC heap and
does not use the Arduino allocator.

New built-in APIs need a firmware update. Updating weirdo alone cannot add
them to a running VM. The language adapters and the Rust implementation must
use matching ABI revisions.

## Display and touch

```python
from weird import display as displays, touch as touches
import time

display = displays.Display(0)
touch = touches.Touch(0)
display.fill(0xf800)
display.show()
print(touch.read())
time.sleep_ms(10)
```

`displays.Display(index)` and `touches.Touch(index)` acquire independent
devices by position in the board's installed resource list. The index is
required. `board.displays()` and `board.touches()` return tuples of available
device IDs, such as `(0, 1)`. Import them with `from weird import board`. An
absent index raises `ValueError`. A board with no devices of a kind returns an
empty tuple.

A board with both features enabled can provide display 0 and touch 0. Adding an index in Python does
not create a peripheral or wiring. The registry allocates nothing and allows
up to four displays and four touch controllers. These share the C ABI's
16-handle budget with the other open peripherals, the console and storage.

### Display methods

| Method | Behavior |
| --- | --- |
| `size()` | Return `(width, height)` in pixels |
| `width()`, `height()` | Return one dimension |
| `fill(color)` | Fill the writable back buffer |
| `fill_rect(x, y, width, height, color)` | Fill a clipped rectangle. Rejects negative sizes |
| `blit_buffer(buffer, x, y, width, height[, stride])` | Copy little-endian RGB565 pixels. Stride is in pixels and defaults to width |
| `show()` | Present the frame, then wait until the old front buffer is safe to draw into |
| `deinit()` | Release this object's claim. Later operations on it raise `ValueError` |

Colors are RGB565 integers from 0 to 65535: red `0xf800`, green `0x07e0`, blue
`0x001f`, white `0xffff`, black `0x0000`. Drawing methods follow MicroPython
framebuffer conventions. The object is not a `framebuf.FrameBuffer`, though,
and does not expose its memory.

The D121 display uses two buffers. `show()` swaps their roles and does not
copy the new frame into the next back buffer. Full-frame drawing can redraw
that buffer. Incremental drawing must track the previous contents of each
buffer, as the multitouch example does. Rust keeps both buffers while scanout
is active, including after errors or `deinit()`.

### Touch

`touch.read()` returns a tuple of `(tracking_id, x, y)` contacts. It returns
`None` when there is no fresh report and `()` when every finger is released.
Tracking IDs follow contacts across reports. Coordinates use the bounds the
board configures. Display and touch indices are independent. `touch.deinit()`
releases the claim.

### Ownership and soft reset

Constructing a device that is already owned raises `RuntimeError`. A
constructor never returns another caller's object. Keep a reference while you
use a device, and call `deinit()` to release it at a known point. The GC also
releases the claim of an unreachable object when it collects it. After that,
construction returns a new owner. Hardware errors raise `RuntimeError` after
Rust returns.

A soft reset invalidates all foreign handles, discards Python objects and
reopens the configured console. Rust keeps the board's controllers and scanout
buffers, and does not repeat memory training or board startup.

## GPIO, UART and I2C

These adapters share Rust's peripheral and pin ownership. Firmware reserves
its console and any enabled display and touch pins, so general peripherals
cannot claim them.

```python
from machine import Pin, UART, I2C
led = Pin("PA6", Pin.OUT, value=0)  # choose an accessible, unreserved PCB pad
led.on()
led.deinit()
uart = UART(2, 115200, tx="PA4", rx="PA5")
uart.write(b"hello")
data = uart.read(32)
uart.deinit()
bus = I2C(0, scl="PA8", sda="PA9", freq=100000)
data = bus.readfrom_mem(0x50, 0x20, 4)  # requires an attached device
bus.deinit()
```

Pin IDs are pad names or integers. The integer form is `bank * 32 + pad`, with
banks A=0 to E=4.

`Pin` supports `IN`, `OUT`, input pull-up and pull-down, `value`, call syntax,
`on`, `off` and `deinit`. Alternate-function and open-drain modes are not
implemented.

`UART` supports 8N1 on the HAL's documented routes. Reads and writes are
nonblocking. Check partial write counts, and expect `None` when no progress is
possible. `any()` reports whether a byte is available without discarding it.
`txdone()` polls physical transmit completion. `readinto` and `readline` use
MicroPython's standard stream implementation. Closing a general UART discards
pending bytes and returns its pins. It does not affect the REPL.

`I2C` supports seven-bit addresses at 100 or 400 kHz with external pull-ups.
It implements `writeto`, `readfrom`, `readfrom_into`, `readfrom_mem`,
`readfrom_mem_into` and `writeto_mem`. `addrsize` selects 8 or 16-bit memory
addresses. Memory reads use a repeated start. Each transfer is limited to 4096
bytes and the HAL's 100 ms deadline. `scan()` probes addresses 8 to 119.
`writeto(address, b"")` sends an address-only probe with STOP. Probes use the
shared software implementation at up to 100 kHz, even on a 400 kHz bus.

`writeto`, `readfrom` and `readfrom_into` accept `stop=False`. This holds the
sequence open for another segment to the same address. To end it, pass
`stop=True`, call the port's `cancel()` extension, or deinitialize the bus.
Empty probes require STOP. You cannot change targets during a held sequence.
`init(freq=...)` switches between 100 and 400 kHz and cancels a held sequence.
A bus that cannot stop safely keeps its pins until a hardware reset.

## Hardware SPI, ADC and PWM

```python
from machine import SPI, ADC, PWM
spi = SPI(1, sck="PB9", mosi="PB8", miso="PB7", baudrate=1000000)
adc = ADC("PA4")
print(adc.read_u16())
```

`machine.SPI(1, ...)` uses the shared SPI1 driver. Its transfer methods and
its mode and bit-order arguments match `SoftSPI` below. `init(baudrate=...,
polarity=..., phase=..., bits=8, firstbit=...)` reconfigures the owned
controller. You drive chip select yourself. QSPI0 and its flash pads are
reserved. The route above is a chip route. Your board may not bring it out to
a free connector.

`machine.ADC` owns one available pad from PA0 to PA5. `read_u16()` scales the
raw 12-bit result to 0 to 65535. The scaling adds no precision. The reference
is nominally 2.5 V. The port does not expose calibrated `read_uv`, attenuation
or sampling-time settings. `deinit()` releases the input.

`machine.PWM("PE12", freq=1000, duty_u16=32768)` shows the API, but do not
copy the pin without checking it. If PE12 drives your backlight, select
another free PWM route. `freq`,
`duty_u16` and `duty_ns` get or set their values. `init` takes the same
settings. Give only one duty form. Frequencies round to hardware divisors, and
the getter reports the achieved frequency rounded to whole Hz. A frequency
change restarts the period and keeps the normalized duty unless you supply a
new one. Each owner claims a whole counter, so no other output can change its
frequency. `deinit()` releases the counter and pin. Inversion is not
supported.

These constructors take pad-name strings or numeric pad IDs. They do not take
a pin away from an existing `Pin` object. Deinitialize that `Pin` first.

## GPIO interrupts

```python
pin = Pin("PA6", Pin.IN, Pin.PULL_UP)  # verify the board wiring first
irq = pin.irq(handler=lambda p: print(p.value()), trigger=Pin.IRQ_FALLING)
pin.irq(handler=None)  # detach
pin.deinit()
```

`Pin.IRQ_RISING`, `Pin.IRQ_FALLING` or both combined select edge detection.
Rust records the hardware event. After Rust returns, MicroPython schedules the
handler with the owning `Pin` as its argument. Events can coalesce while
Python is busy, and a full queue keeps one pending notification. The port
refuses `hard=True` and level triggers.

The returned IRQ object supports `trigger()` and `flags()`. `trigger(0)`
detaches. `flags()` reports the last dispatched trigger mask, so in both-edge
mode it cannot tell which edge arrived. An active registration keeps its `Pin`
and callback alive until a detach, `deinit()` or soft reset. Callbacks that a
detached registration queued never reach a replacement handler.

## Software SPI

```python
from machine import SoftSPI
bus = SoftSPI(sck="PA10", mosi="PA11", miso="PA12", baudrate=100000)
```

`SoftSPI` runs an upstream embedded-hal software SPI over owned Rust GPIO.
Choose unreserved pads connected to your device. It supports all four polarity
and phase combinations, MSB or LSB first, and eight-bit transfers. Requested
rates range from 10 kHz to 500 kHz, and software overhead makes the real rate
lower. `read`, `readinto`, `write` and `write_readinto` use caller buffers,
and exact in-place transfers are allowed. Drive chip select separately with
`Pin`. `deinit()` releases the bus. QSPI pins connected to NOR stay reserved.

## Persistent files

Persistent profiles can declare a filesystem partition. `weird.storage.Flash()`
claims it as a standard block device. It cannot reach the loader or
application partitions. All operations are synchronous and bounds-checked.
Without a supported partition, construction raises `OSError(ENODEV)`.

At startup the firmware mounts an existing LittleFS2 volume at `/`. If it
cannot mount one, it leaves the bytes alone and continues to the frozen
application and the REPL. It never formats automatically.

> [!WARNING]
> Formatting erases everything in the filesystem partition, including any old
> factory resources stored there.

To create a filesystem, stop the application and run:

```python
from weird.storage import Flash
import vfs
flash = Flash()                 # only when startup did not mount a volume
vfs.VfsLfs2.mkfs(flash)
vfs.mount(vfs.VfsLfs2(flash), "/")
with open("hello.txt", "w") as f:
    f.write("hello from MicroPython")
```

Once the volume is mounted, use `open`, `os.listdir`, `os.mkdir`, `os.remove`
and `os.rename`. Do not deinitialize a mounted block device. Close files and
unmount first. A soft reset flushes file finalizers before it revokes foreign
handles, then remounts storage. File modification times use the epoch because
the runtime has no RTC.

The block API implements `readblocks`, `writeblocks` and `ioctl`, with a
4096-byte erase size. Extended writes need an explicit block erase. Simple
full-block writes erase their destination first. As MicroPython's block
protocol requires, transfers return zero on success or a negative errno on
hardware failure. Invalid arguments raise exceptions. `Flash` owns one
configured partition. Other partitions are not discoverable devices.

The Arduino `LittleFSFS` adapter builds the same LittleFS2 sources and can
open the same volume. Use [`weirdo fs`](weirdo/cli.md#fs) to transfer
application and data files without rebuilding firmware.

### Import order

New firmware searches the current directory, then `/lib`, then frozen
modules. It can load portable `.mpy` bytecode. A `/main.py` on the filesystem
overrides the frozen application. Remove it and the frozen one runs again at
the next soft reset. See [MicroPython libraries](micropython/libraries.md) for
deploying packages.

## Frame buffers

Use upstream `framebuf` for lines, polygons, text, scrolling and blitting.
This snippet needs display 0 to be unclaimed. At the multitouch REPL, use the
existing `display` object as `screen` instead.

```python
import framebuf
from weird import display as displays
screen = displays.Display(0)
canvas = framebuf.FrameBuffer(bytearray(128 * 32 * 2), 128, 32, framebuf.RGB565)
canvas.fill(0x001f)
canvas.text('Hello', 0, 0, 0xffff)
canvas.rect(0, 12, 20, 16, 0x07e0)
screen.blit_buffer(canvas, 8, 8, 128, 32)
screen.show()
```

A `FrameBuffer` keeps its backing buffer. Keep that buffer's size fixed while
the framebuffer exists. Changing pixels is fine. `blit_buffer` checks
dimensions, stride and source length, clips the destination and copies
synchronously into the HAL-owned back buffer. DMA never holds Python storage,
so you can reuse it as soon as the call returns. Nothing appears until
`show()`. The input is little-endian RGB565. Convert monochrome or paletted
canvases into an RGB565 canvas with `FrameBuffer.blit` first.

The GC heap is 64 KiB, so draw in tiles instead of allocating a full-screen
RGB565 buffer. The two-buffer drawing rules above still apply.

## Timers, resets and the watchdog

```python
from machine import Timer
updates = 0

def tick(timer):
    global updates
    updates += 1

timer = Timer(-1, period=100, mode=Timer.PERIODIC, callback=tick)
# Later:
timer.deinit()
```

Virtual `Timer(-1)` uses the HAL's monotonic counter and upstream's soft-timer
queue. Callbacks run through the VM scheduler. `period` is an integer in
milliseconds. `freq` accepts integer rates from 1 to 1000 Hz and converts them
to whole-millisecond periods with `1000 // freq`. Rates that do not divide
1000 come out approximate, so use `period` when the interval matters. Up to 16
timers can be active. Missed periods coalesce, and long native operations can
delay delivery. The port rejects hardware timer IDs and `hard=True`.
Deinitializing or replacing a timer cancels its queued callbacks. A soft reset
cancels all timers. Active timers keep their callback and owner alive through
GC.

`machine.soft_reset()` uses upstream SystemExit handling, like Ctrl-D.
`machine.reset()` requests a whole-chip watchdog reset. Close open files
first, because a hardware reset runs no Python finalizers.
`machine.reset_flags()` returns the raw D121 WRI bits without clearing them:
power-on bits 0 and 1, external reset bit 8, debug bit 9, watchdog bit 10 and
thermal bit 11. These are chip flags, not a portable reset-cause enumeration.

`machine.WDT(0, timeout=5000)` owns the watchdog, and `feed()` restarts its
interval. Timeouts from 1 to 60000 ms are supported. The watchdog input is a
nominal 32000 Hz derived from OSC24M / 750, so accuracy follows that
oscillator. The watchdog keeps running after GC, handle release or a VM soft
reset. No `deinit()` can disable it. Reopening it after a soft reset starts a
new interval.

There is no `machine.RTC`. The D121BAV has no supported internal calendar RTC.
The vendor's D12x hardware guide uses an external I2C RTC for retained time.
The port has no software wall clock either. Ticks, sleeps and timers use the
monotonic hardware counter and work without calendar time.

## Limits

- D121 only. No MicroPython on CH32X035.
- No floating point, and no native or Viper code.
- No `machine.RTC`, no alternate-function or open-drain `Pin` modes, no PWM
  inversion, no hardware timers.
- Custom D121 boards must use the existing drivers and pin routes. Named PSRAM
  reservations and custom application linker scripts are not available.
- Some upstream packages need built-in modules this port does not have.

## Status

| Area | Evidence from D121BAV testing |
| --- | --- |
| Startup, console, REPL | Passed, including persistent boot, BOOT recovery and cold start |
| Display and touch | Responsive multitouch passed |
| I2C | Scans, address probes, held transactions and repeated-start reads at 100 and 400 kHz against the onboard touch controller. No other route or external device qualified |
| ADC, PWM | ADC conversions and PWM configuration tested; accuracy and waveforms unqualified |
| GPIO interrupts | Deferred edge callbacks tested with the touch controller |
| SPI, UART, GPIO | Host VM and target build coverage; electrical acceptance with external peripherals pending |
| Storage | Host tests, plus D121BAV file writes, imports, soft resets, firmware replacement and persistence after USB power reconnection |
| Timers | One-shot, periodic, GC and VM-reset cancellation tested in RAM and persistent firmware |
| Watchdog and reset | A RAM test passed feeding and expiry back into installed firmware. The persistent image passed `machine.reset()` and expiry across a VM reset, with saved files preserved |

Records:
[runtime parity](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/validation/runtime-parity-2026-10-31.md),
[runtime expansion](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/validation/runtime-expansion-2026-10-31.md),
[watchdog clock](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/validation/watchdog-clock-2026-11-01.md),
[RTC investigation](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/validation/d121-rtc-2026-11-01.md),
[CH32X035 feasibility](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/validation/ch32x035-micropython-feasibility-2026-11-11.md).
