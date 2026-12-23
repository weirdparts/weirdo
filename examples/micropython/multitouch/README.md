# MicroPython multitouch

This example draws up to five colored squares on a blue background. Colors
follow tracking IDs, and a square disappears when its finger lifts.
`touch.read()` returns a tuple of `(tracking_id, x, y)` tuples. `None` means no
fresh report. An empty tuple means every finger lifted.

The example remembers the markers in each physical framebuffer. It erases old
squares before it draws new ones, so each update touches only small rectangles
and never clears the whole screen. The marker history advances after each
successful display swap.

Rust keeps the touch controller, scanout and framebuffers. Python draws
through the board's display object and never borrows hardware memory. The
display object clips coordinates to the screen. A hardware failure raises
`RuntimeError`.

This directory is a complete `weird.toml` project. Copy it anywhere, then run
these commands from that directory with a current weirdo installation:

```sh
weirdo sync
weirdo build
weirdo --port /dev/cu.usbserial-110 run --initiate
```

Use your port from `weirdo ports`. Close other monitors and remove any
recovery SD card. Before `run`, hold BOOT, tap RESET, keep BOOT held for two
seconds, then release it. Weirdo uploads both RAM stages and opens the
terminal. RESET stops the demo. Flash stays untouched.

`source_dir = "src"` selects the application code. The builder writes
`target/weirdo/q343/application.wapp`. It uses the runtime sources bundled
with weirdo and does not refer back to this repository. It installs the
pinned toolchain and upstream sources under `.weirdo/`. You do not need to set
up a compiler or headers. See the
[foreign project guide](../../../docs/reference/micropython.md)
for prerequisites, supported language facilities and limitations.

## Install in flash

To start MicroPython after a reset or power cycle, enter BOOT/RESET download
mode and run:

```sh
weirdo --env q343-flash --port /dev/cu.usbserial-110 flash --initiate
```

This builds and verifies the persistent loader and application, then replaces
the installed firmware. After it reports `Flash verified`, tap RESET without
BOOT. The loader samples BOOT before memory initialization or Python runs. If
you hold BOOT across RESET, the board returns to the ROM loader even if
`main.py` hangs. An invalid application also returns the board to the ROM
loader. See
[flash and recovery](../../../docs/reference/chips/d121/flash-and-recovery.md)
for interrupted-update recovery.

## Open the REPL

```sh
weirdo --port /dev/cu.usbserial-110 monitor
```

Press Ctrl-C to stop the demo and reach `>>>`. You can then run:

```python
# The interrupted demo's display variable already owns the device.
display.size()
display.fill(0xf800)
display.show()
```

On this board, a receive error can drop the first input byte after a USB power
cycle or serial break. If Ctrl-C gets no response, press Enter, then Ctrl-C.
MicroPython's `mpremote` uses the same connection sequence.

Ctrl-D at the friendly prompt soft-resets Python and restarts `main.py`.
Ctrl-] disconnects the host terminal without stopping the board. Ctrl-A enters
the upstream raw REPL, and Ctrl-B returns to the friendly REPL. A soft reset in
raw mode stays in raw mode and does not start `main.py`. Ctrl-C also
interrupts Python loops and sleeps. The VM raises the exception only after a
native hardware call finishes or times out, so Rust keeps safe ownership of
its resources.

`monitor` never uploads firmware. If it prints `UI ...` instead of responding
to Ctrl-C, the board is running the Rust example. Install MicroPython with
`flash`, or use `run` for a temporary RAM session that ends on hardware reset.

## Files and packages

The builder freezes `src/main.py` and the other Python modules under `src/`
into the application. The default RAM profile has no filesystem partition.
The `q343-flash` profile reserves 13.75 MiB for LittleFS, and firmware
updates keep it. An existing compatible volume mounts at startup. An
unformatted or unknown volume needs explicit setup through the
[storage API](../../../docs/reference/micropython.md).

On a mounted filesystem, `boot.py` runs before `main.py`. If the filesystem
holds a `main.py`, it runs instead of the frozen demo. A soft reset clears
REPL variables. Files written with `open()` persist. A raw REPL soft reset
skips user startup files, so host tools can manage packages.

Declare libraries in `weird.toml`. Then, with the board already running
MicroPython, run `weirdo deploy` to install `.py` or compatible portable
`.mpy` packages. Deployment needs no BOOT/RESET and no firmware rebuild. See
[package deployment](../../../docs/reference/micropython/libraries.md)
for commands, compatibility and recovery. Use
[weirdo fs](../../../docs/reference/weirdo/cli.md) to upload and
download application and data files, including `/main.py`, without
rebuilding firmware.

The port includes `time`, `gc`, `input()`, `micropython.kbd_intr()`, machine
peripherals and arbitrary-precision integers. Floating point and the
native/Viper emitters are disabled. Construct owners with
`displays.Display(0)` and `touches.Touch(0)`, as in `main.py`. Use
`time.sleep_ms()` for delays. See the
[device API](../../../docs/reference/micropython.md) for
enumeration, buffer behavior and object lifetimes.

The `weird` module needs matching Rust-backed firmware. Stock MicroPython
does not have it. The runtime is experimental. See the
[support matrix](../../../docs/reference/support.md) for
hardware qualification and the
[roadmap](../../../docs/reference/roadmap.md) for remaining
work.
