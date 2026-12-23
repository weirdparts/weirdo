# D121 hardware diagnostics

Unpublished development firmware for controller inspection and hardware
acceptance tests. These binaries are not part of `weirdo build --list` or the
installed SDK. They require this repository checkout.

From this directory:

```sh
weirdo --env console build
weirdo --env psram build
weirdo --env embassy-panel build
```

The local `weird.toml` selects each binary and its features through an explicit
Cargo manifest. Other environments are `scanout`, `panel`, `touch` and
`flash-inspect`. `panel-396mhz` runs the async panel acceptance test with
an explicit 396 MHz CPU clock. `weirdo --env NAME run` builds and uploads to SRAM after manual
BOOT/RESET. These diagnostics do not program flash.

`console` retains register snapshots, async echo and heartbeat reporting.
`flash-inspect` is a read-only factory NOR inspector restricted to Q343 wiring.
Weirdo's required loader payloads live separately in
[crates/weirdo/firmware/d121](../../../../../crates/weirdo/firmware/d121).

## SRAM diagnostic

```sh
# Install the Rust CLI first; see docs/src/content/docs/start/install.mdx.
# Enter ROM download mode with BOOT + RESET first.
weirdo --env scanout run --initiate --seconds 60
```

The build preset uses size optimization `z` to fit the existing SRAM window and keeps
the 4 KiB stack reserve. The diagnostic initializes and tests PSRAM, draws red
and blue frames through `DrawTarget`, and requests 12 alternating presentations.
It checks that hardware frame CRCs repeat for each color and differ between
colors, while separately using the remaining PSRAM. It leaves panel/backlight
pins unassigned and writes no flash. Its porch values are synthetic test values,
not a verified Q343 profile.

## Physical-panel diagnostic

```sh
# Install the Rust CLI first; see docs/src/content/docs/start/install.mdx.
# Enter ROM download mode with BOOT + RESET first.
weirdo --env panel run --initiate --seconds 45
```

This enables the board's RGB route and backlight after PSRAM tests and stable
scanout. It alternates red and blue for 12 frames at half-second intervals, then
leaves eight vertical bars and a one-pixel white border. From left to right the
bars are white, yellow, cyan, green, magenta, red, blue, and black. The image runs
entirely in SRAM, writes no flash, and retains the 4 KiB stack reserve. Reset
boots the current flash image. The dedicated PSRAM diagnostic retains detailed memory
failure reporting; the physical binary omits that formatting to fit SRAM.

Register sources are the [D12x user manual](https://aicdoc.artinchip.com/out/downloads/D12x_User_Manual.pdf)
and [Luban-Lite 77fbe30d](https://github.com/artinchip/luban-lite/tree/77fbe30dd2de366fae702ece84e1694153d94591),
particularly `hal/display/aic_hal_de.c`, `drv/display/drv_rgb.c`, and `hal/cmu/`.

## Embassy panel demo

```sh
# Install the Rust CLI first; see docs/src/content/docs/start/install.mdx.
# Enter ROM download mode with BOOT + RESET first.
weirdo --env embassy-panel run --initiate --seconds 60 \
  --log /tmp/weird-hal-embassy-panel.log
```

The [demo](src/bin/embassy-panel.rs) uses the existing board
profile and `Scanout::wait_present` with Embassy's `Delay`. It starts three tasks:

- Display: alternate red and blue for 12 frames, then move a yellow square
  horizontally across a blue background through the RGB565 `DrawTarget`.
- UART: echo received bytes and report status every second, even during traffic.
- Heartbeat: increment a counter every 10 ms, independently of the other tasks.

Every presentation polls its wait future once, requires `Pending`, drops it,
checks that neither buffer is writable, and resumes waiting. Completion must
restore access to the back buffer. During the 12-frame startup test, hardware
CRCs must repeat for each color and differ between colors. The heartbeat must
also advance during each async presentation wait, before the inter-frame delay.
`PANEL PASS` means these firmware checks passed; animation continues afterward.

Telemetry counters use eight hexadecimal digits. `cancelled` can be ahead of
`frames` because a presentation is pending and the report reads counters across
awaits. A failure turns off the backlight, retains display memory ownership,
and leaves the UART and heartbeat tasks running. The `error` field identifies:

| Code | Failed check |
| --- | --- |
| 1 | Framebuffer layout |
| 2 | CPU access to display buffers |
| 3 | Presentation submission |
| 4 | Presentation wait, including underflow or timeout |
| 5 | First wait poll completed unexpectedly |
| 6 | Repeated frame CRC |
| 7 | Heartbeat progress during presentation |

PSRAM training and initial display setup remain synchronous in the async main
task before its first await. Presentation sleeps between register polls; display interrupts are not
implemented. The binary fits the existing SRAM image window and preserves the
4 KiB stack reservation. Upload verifies SRAM readback and leaves flash unchanged.

## SRAM touch diagnostic

Run from this directory:

```sh
# Install the Rust CLI first; see docs/src/content/docs/start/install.mdx.
# Hold BOOT, tap RESET, release BOOT.
weirdo --env touch run --initiate --seconds 120
```

The diagnostic reads the identity block, requires `911\0`, and reads the existing
configuration's dimensions and contact limit. It then uses
`gt911::Gt911Blocking` to initialize normal operation and poll a single contact.
It reports presses, movement, releases, and periodic heartbeat progress. It
does not rewrite the GT911 configuration block. The upstream driver's normal
command and touch-status writes are volatile protocol operations.

After `TOUCH READY`, tap near each corner, drag across the screen, and release.
The panel stays disabled, so use the physical glass boundaries for this test.
Verify coordinates increase left-to-right and top-to-bottom before adding any
coordinate transforms or combining touch with the display. The controller's
stored dimensions are reported rather than assumed to be 480 x 272.

The diagnostic runs Embassy with a touch task and an independent timer task.
I²C calls and UART logging currently block within the touch task, which yields
for 10 ms between polls. This is not an async I²C implementation. Multitouch,
interrupt-driven acquisition, and shared-bus scheduling are outside this
single-contact diagnostic. The image runs in SRAM and the loader leaves flash
unchanged; normal RESET boots the current flash image.

The [interactive demo](../../interactive-demo.md) supports up to five contacts through
`weird-gt911`. The standalone diagnostic remains useful for inspecting identity
and coordinate configuration without enabling the display.

Register sources: [D12x user manual](https://aicdoc.artinchip.com/out/downloads/D12x_User_Manual.pdf),
sections 4.1, 8.1, and 12.3, plus
[Luban-Lite I²C definitions](https://github.com/artinchip/luban-lite/blob/77fbe30dd2de366fae702ece84e1694153d94591/bsp/artinchip/include/hal/hal_i2c.h).

## Memory diagnostic

Run from this directory:

```sh
# Enter ROM download mode with BOOT + RESET first.
weirdo --env psram run --initiate --seconds 60
```

The diagnostic runs six full-capacity data patterns, clears memory, then draws
and verifies two framebuffers. It prints identification, clock and training
results. It does not enable the panel or write flash.

Applications can request the same exhaustive test through `Psram::test_and_clear`
before splitting storage. Normal initialization trains and clears memory but
does not run all six patterns on every boot. Functional tests are not
qualification across temperature and voltage.

## PSRAM instruction execution diagnostic

```sh
# Enter ROM download mode with BOOT + RESET first.
weirdo --env psram-exec run --initiate --seconds 30
```

This copies two 12-byte RV32 leaf functions into owned PSRAM and calls each 64
times at three addresses. The second function replaces the first at the same
address to check instruction visibility after `fence.i`. Each phase verifies
the copied bytes, return values and adjacent guard bytes. Startup, stack,
statics and control code remain in SRAM; interrupts must be disabled.

`PSRAM EXEC PASS calls=384` means every call returned the expected result. The
initial CSR report records the cache state. A pass qualifies only this bounded
test under that state, not application loading, cache-enabled execution or a
PSRAM stack. A failed instruction fetch may trap; use manual BOOT/RESET to
recover. The diagnostic neither writes flash nor changes the public PSRAM API.
The [Q343 validation record](../../validation/jc4827q343-psram-exec-2026-10-28.md)
records a passing run with caches disabled.

The separate `psram-app` environment extends this to a compiled C program with
globals, read-only data, its own PSRAM stack and calls back into Rust. Build it
through the [runtime probe script](../../runtime-probes/README.md), which creates
the embedded C image before invoking Cargo. It remains an internal returning
call test; it does not accept arbitrary applications or write flash.

## SD recovery

From the repository root, generate a fresh directory of recovery files:

```sh
sh docs/internal/development/tools/d121-recovery.sh /tmp/q343-recovery
```

The internal script uses Weirdo's Rust builder and packer to build the SRAM
flash agent from the checkout. It writes `RECOVER.AIC` and `bootcfg.txt` with
`boot0=RECOVER.AIC`. It refuses existing output directories, never chooses or
formats a disk, and does not connect to the board. `WEIRDO_BIN` can select a
locally built CLI executable.

Copy both files to the root of a FAT32 or exFAT SD card, preserving any existing
boot files. An MBR/exFAT card has been tested on Q343. Eject it, insert it into
the board and tap RESET without BOOT. The agent starts disarmed at 115200 baud.

```sh
weirdo --board guition-jc4827q343 info flash --attach --baud 115200
weirdo --board guition-jc4827q343 info flash --attach --baud 115200 --set-baud 460800
```

Subsequent commands use `--attach --baud 460800`. Remove the card before testing
normal flash boot or software BOOT recovery. Backups remain an explicit `dump`
command.

Passing `--rom` as the script's second argument packages the minimal payload
that attempts ROM-loader entry instead. This route is not qualified on Q343;
use the default flash-agent payload for recovery. The local `sd-flash-agent`
and `sd-rom-recovery` environments select these payloads without exposing them
as application examples or public CLI subcommands.
