# Logica browser lesson, 2026-12-21

| Target | Result |
| --- | --- |
| CH32X035G8U6, Arduino, internal flash | Installed the 24,952-byte lesson on the replacement Logica. The ROM verified the image and acknowledged reset. |
| WebUSB ROM uploader | Physical Web Serial reset, WebUSB programming, verification and serial control passed in Google Chrome and Chromium through Electron. |
| Serial controls | All four commands returned the expected replies over USB CDC. The 1200-baud recovery request worked twice. LED timing remains unmeasured. |
| Blocking Rust, Embassy, MicroPython, other boards | No runtime or boot path changes. No new browser images for these targets. |

The [generator](../../../../web/tutorial/build.py) builds the
[sketch](../../../../web/tutorial/logica.cpp) with a 3.3 V supply, D1 on
PB12 active high and BOOT on PC17 active high. The application uses the
existing interrupt-driven 1200-baud recovery and the early BOOT check.
The [manifest](../../../src/lessons/sha256.json) records the shipped
image. The browser can restart a running Weirdo sketch at 1200 baud.
**Use BOOT** remains available for first uploads and recovery. Both paths
check the ROM chip and UID twice and require confirmation before erasure. USB cannot
back up the old program. The chip ID cannot distinguish Logica from
another board using the same chip.

The [USB tests](../../../../web/test/logica.test.js) decode the outgoing
WASM packets and compare the program and verify passes with the lesson
bytes. A separate Chrome test used simulated WebUSB and Web Serial
devices on the production docs build. Desktop and mobile layouts passed
connection, cancellation, confirmation, transfer and four serial commands.
Manual BOOT, USB-only, serial-only and unsupported browsers retained
their fallback paths.
A host test of the sketch with a simulated clock checked 500 ms and
250 ms half periods and steady on and off.

## Replacement board

On macOS the replacement enumerated as `1a86:55e0` at 12 Mbps on hub
1-1 port 2. The first connections lasted about 9.8 seconds each.
Open the picker before connecting and choose the device promptly.

For the hardware run, Node loaded [openLogica](../../../../web/logica.js)
and the checked-in WASM. A local PyUSB adapter supplied the USB transfers
on that port. The loader returned chip bytes `56 23` twice. The UID and
protection checks passed. The uploader checked the lesson against the
manifest, erased 25 KiB, wrote and verified the image, then received a
successful reset reply. The board briefly returned to the WCH loader
before starting the sketch as `1209:0001`, product `Logica`.

At 115200 baud, sending `s`, `f`, `0`, `1`, `s` returned the expected
1 Hz, 2 Hz, off, on and 1 Hz replies. Two changes to 1200 baud from
that port entered the WCH loader without any button presses.

- After identification and a configuration read, the loader answered
  another configuration read with identical bytes after 25 seconds of
  inactivity. A reset command returned to the sketch.
- With no commands, the loader returned to the sketch after about
  10 seconds. The serial command sequence passed again after both tests.

These timings describe one board. The browser still needs permission
to open the loader before the initial window closes.

## Standalone Google Chrome

Chrome 159.0.8154.113 on macOS ran the production docs build at
`e9e3ab3` on localhost. The operator selected Logica, the WCH loader,
then Logica again in Chrome's native pickers. No board buttons, local USB
adapter or simulated device were involved.

The page restarted the running lesson at 1200 baud and identified the
CH32X035G8U6. The test checked there was one WCH device on the expected
hub port and confirmed replacement. Chrome downloaded the 24,952-byte
lesson and displayed **Sketch verified**. Logica returned on the same
port. The browser's serial monitor received the expected replies for
1 Hz, 2 Hz, off, on and 1 Hz. The test closed serial with the sketch
running at 1 Hz.

On earlier attempts the WCH device timed out before selection. Cancel
the empty picker, wait for Logica to reappear, then select **Connect
Logica** and **Start loader** again. The reset is automatic. Chrome
still requires device selection.

## Chromium through Electron

The production docs build ran on localhost in Chromium 156.0.8078.159
through Electron 45.8.2 on macOS. The test used Electron's device
selection callbacks for the Logica port and the newly connected WCH
device on the same hub port. All traffic went through the page's native
Web Serial and WebUSB APIs. No button presses were needed.

1. Select Logica, then start the loader. The USB chooser opened before
   the serial reset. Chromium detected the new WCH device and the page
   identified the CH32X035G8U6.
2. Wait 12.5 seconds with the loader ready. Confirm replacement.
   The page downloaded the lesson, programmed it, verified it and
   reported a successful reset. Logica returned on the same hub port.
3. Open serial and test slow, fast, off, on and slow. The serial monitor
   displayed all five expected replies. Close serial.

Opening serial streams during the 1200-baud reset crashed the Chromium
renderer as the port disappeared. The [reset path](../../../../web/transport.js)
now opens and closes the port without acquiring either stream. The
[transport tests](../../../../web/test/transport.test.js) enforce this.

## Original board

The Mac reported repeated USB resets at hub 1-1 port 2. The failures
followed Logica to hub 2-1 port 2 using the cable and port that worked
with Diretta. Reversing the plug did not bring up a WCH ROM or CDC
identity. The browser could not open the board. No flash write occurred.

Check the board revision before trying more loader changes. The
[first V0 fabrication files](https://github.com/weirdparts/weird.parts/tree/dc67875/boards/first-run/chiare)
have two missing ground connections in KiCad DRC. U1 pad 29 and the
bottom left ground pad J2.14 are on one island. U2 pad 2, USB ground
J1.A12 and J2.2 are on another. J1.A1, J1.B12 and R3.2 form a third.
The [revised V0](https://github.com/weirdparts/weird.parts/tree/5c44bad/boards/first-run/chiare)
and V1 connect these grounds. The links use the board's earlier name,
Chiare. Both V0 layouts have the same revision label. With USB and all
other connections removed, check continuity between J2.2 (below +3) and
J2.14 (below A6) on V0. This is a possible cause, not a measurement of
the assembled board.

## Hardware follow-up

1. Check the physical D1 output and measure both blink rates.
2. Power-cycle with BOOT released and check the sketch restarts. Verify
   entry to the ROM with BOOT held and through the CLI’s 1200-baud
   trigger. Reconnect without an erase to check identification.
