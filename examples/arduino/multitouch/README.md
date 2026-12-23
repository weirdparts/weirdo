# Arduino multitouch

This sketch draws up to five colored squares on a blue background. Each square
follows a touch tracking ID. Each physical buffer has its own marker history.
The sketch erases its old squares before it draws new ones. Overlaps and
releases leave no trails, and no update needs a full-screen clear.

The sketch uses `setup()` and `loop()` with the experimental `Weird` library.
Rust owns the GT911 bus, display controller and both framebuffers. `present()`
blocks until the driver retires the previous front buffer, and a driver
timeout bounds the wait.

Include `weird/Display.h` for drawing and `weird/Touch.h` for input.
`weird/Time.h` supplies the separate `weird::time::sleepMs()` helper.
The project turns on both the `display` and `touch` features.

`weird::Display` and `weird::Touch` claim separate device handles with
`begin(index)`. The index defaults to 0. Each object's operations use its own
handle. `end()` releases the claim, and so does a local object's destructor.
Objects cannot be copied. The Q343 installs one device of each kind. Closing a
claim leaves the hardware and scanout buffers with Rust, so another object can
reopen the device safely.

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
[foreign project guide](../../../docs/reference/arduino.md) for
prerequisites, supported language facilities and limitations.

## Install in flash

Enter BOOT/RESET download mode, then run:

```sh
weirdo --env q343-flash --port /dev/cu.usbserial-110 flash --initiate
```

This builds, programs and verifies the persistent loader and application. Tap
RESET without BOOT after `Flash verified`. If you hold BOOT across RESET, the
board returns to the ROM loader before any sketch code runs. Replacing the
application keeps the configured filesystem partition, including an installed
MicroPython filesystem. See
[flash and recovery](../../../docs/reference/chips/d121/flash-and-recovery.md).

To create a minimal Arduino project, run
`weirdo init my-app --board guition-jc4827q343 --runtime arduino`.
Arduino IDE packaging is deferred. Other boards need their own verified
display and touch configuration. See the
[Arduino API](../../../docs/reference/arduino.md),
[support matrix](../../../docs/reference/support.md) and
[roadmap](../../../docs/reference/roadmap.md) for supported
methods and remaining work.
