# Chiare catalog support, 2026-12-22

The [Chiare definition](../../../../board-definitions/chiare.toml) covers
CH32X035G8U6 boards including LOGICA V1. The first-run board has D1 on PB12,
BOOT on PC17 (USB D+), a 3.3 V supply and the USB console on PC16 and PC17.
Both controls are active high. The preset uses the existing CH32 startup,
WCH ROM uploader, development USB ID `1209:0001` and product name `Chiare`.
PC18 and PC19 stay free for SWD.

| Board and boot | Rust | Embassy | Arduino | MicroPython | Weirdo and templates | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| Chiare, CH32X035G8U6 internal flash | Starter passed on hardware. LED and ADC examples built | Starter passed on hardware. USB echo with D1 example built | Starter, tutorial and edited offline IDE sketch passed on hardware | Unsupported, [VM exceeds flash](ch32x035-micropython-feasibility-2026-11-11.md) | Named preset and board snapshot. 60 KiB application, 2 KiB data | All five images booted and entered the ROM loader at 1200 baud. Manual BOOT passed on the Arduino tutorial after RESET and at power-up |
| Custom CH32X035G8U6 | Unchanged | Unchanged | Unchanged | Unsupported | Generic 28 KiB scaffold remains available. A copy made with `--custom --from chiare` gets the custom layout | User wiring still required |
| CH32X035C8T6 | HAL guide cross-build | HAL guide cross-build | Existing template | Unsupported | No preset or layout change | Unchanged |
| Diretta, custom AG32 and D121 | Not affected | Not affected | Not affected | Not affected | No changes to those boards' presets | Diretta and Chiare have the same USB IDs. Automatic port selection distinguishes the advertised product |

## Checks

- `weirdo board list`, `weirdo board check board-definitions/chiare.toml`
  and `weirdo init NAME --board chiare --runtime RUNTIME` exercise the
  shared catalog. The [init tests](../../../../crates/weirdo/src/init/tests.rs)
  verify the three profiles, USB configuration and rejection of MicroPython.
- The [guide builds](../../../../scripts/check-hal-guides.py) use the commands
  from the guides. The Chiare LED and analog examples occupied 16,128 and
  16,420 bytes. Embassy USB echo with D1 occupied 22,388 bytes.
- The [Arduino packager](../../../../web/compiler/prepare.py) compares the
  IDE starter files with a fresh CLI project before capturing the native
  link inputs. The [IDE tests](../../../../app/test/browser.test.mjs)
  cover offline builds and import of the original starter. Existing
  folders remain on disk with their original files.
- The [uploader tests](../../../../web/test/chiare.test.js) verify a
  61,440-byte application and reject 61,441 bytes before erasure. The last
  2 KiB remain outside the application. This is a simulated ROM check.
- With a running Chiare and a running Diretta connected, receive-only
  monitoring from the generated project and standalone
  `weirdo --board chiare monitor` both selected the Chiare port at
  115200 baud without an explicit path.

| Build | Flash bytes | SHA-256 |
| --- | ---: | --- |
| Rust starter | 19,232 | `18ebfd84cfe9f05a9a83be95d69d54527b7ae0124a8da824ee9712607b5db8ac` |
| Embassy starter | 23,260 | `ab734ecbeb2ababc9018fdb9a30244b50160bd2cd20ab6206ef1985d07195d1b` |
| Arduino starter | 24,912 | `0986ddee062febaec6085d5ac50500e0ef1a277d728ffc307438dd128b803a08` |
| Arduino tutorial | 24,952 | `716509d76d02438c33d5c4d86885456b9cbbf0a228c755794c9597302388de33` |
| Edited offline browser sketch | 25,888 | `fe76376cc382d4e8bbc2a73ccf727580d67d5045c6d508da87a0b559fdec4335` |

## Physical Chiare

A Chiare and a Diretta were connected to the same Mac throughout the test.
The [previous tutorial](chiare-web.md) responded to all four commands before
the first upload. The tests below use the named preset. The five hashes above
identify the unpadded application images.

1. From each project directory, run `weirdo flash` with the built ELF, in
   order from Arduino to blocking Rust to Embassy. No explicit serial port,
   UID or BOOT press was needed. Each transfer identified the same
   CH32X035G8U6, verified the program and acknowledged reset. At 115200 baud
   each starter echoed random messages of 8, 63, 64, 65, 128 and 256 bytes
   exactly. The following upload exercised each starter's 1200-baud reset.
2. Open the production IDE in Chromium 156 through Electron 45.8.2 on macOS.
   After the service worker takes control, switch offline, reload, change
   `D1 on` to `POC42` and build. The 25,888-byte result displayed the same
   hash prefix as the [Chrome test](../../../../app/test/browser.test.mjs).
   The test harness selected the Chiare serial port and the newly attached
   WCH loader on the same hub port. Chromium used real Web Serial and WebUSB
   for the reset, transfer, verification and reconnect. The IDE monitor
   received `POC42` for `1` and the expected replies for `s`, `f` and `0`.
   This exercises the IDE end to end with automated device selection.
   Standalone Chrome's picker was tested separately with the earlier lesson.
3. Use the CLI to flash the [current tutorial](../../../src/lessons/chiare.bin)
   from its matching ELF. Its serial replies confirmed 1 Hz, 2 Hz, off, on
   and 1 Hz again. Request the loader at 1200 baud and send no ISP commands.
   The ROM appeared as `1a86:55e0` for about ten seconds. Chiare returned as
   `1209:0001` and passed the same serial sequence again.

The [original browser proof](chiare-browser-compiler.md) used the custom
profile and a USB adapter. The current test used the IDE's own upload path.
Serial replies check the command handler. D1 timing and the upper flash
boundary have not been measured on this board.

### Manual recovery with the Arduino tutorial

The operator confirmed that D1 was blinking, then tried both BOOT sequences
in order. The macOS USB log recorded the following events on hub port
`01120000` on 2026-12-22. Times are local to the test Mac (EST).

| Action | WCH loader appeared (`1a86:55e0`) | Chiare returned (`1209:0001`) |
| --- | --- | --- |
| Hold BOOT, tap RESET, release BOOT after one second | 09:00:07.747 | 09:00:17.734 |
| Unplug, hold BOOT while reconnecting, release BOOT | 09:00:33.860 | 09:00:43.846 |

Both times the loader waited about ten seconds and returned to the saved
sketch without a flash write. After the second restart, the same USB serial
number appeared on the same port. At 115200 baud the commands `s`, `f`, `0`,
`1`, `s` returned the expected responses and left D1 set to blink at 1 Hz.
