# Browser lessons, 2026-12-21

| Board and path | Blocking Rust | Embassy | Arduino | MicroPython | Browser and recovery |
| --- | --- | --- | --- | --- | --- |
| Diretta USB RAM | Physical loader accepted 1 and 2 Hz blink plus echo | Unsupported | Unsupported | Unsupported | Current loader and 1200-baud reset. Full power cycle returned to the prior saved program. |
| Diretta USB flash | Built both variants | Unsupported | Unsupported | Unsupported | Simulated upload and explicit confirmation only. No persistent write in this test. |
| Chiare CDC | Unchanged | Unchanged | Existing switch sketch | Unchanged | Browser serial buttons simulated. Upload still uses the CLI. |
| Aria, custom boards and SWD | Unchanged | Unchanged | Unchanged | Unchanged | No browser upload path. |

The [asset generator](../../../../web/tutorial/build.py) built 6,552-byte
RAM programs, 4,324-byte flash programs and 99,944-byte FPGA images with
the CLI at `8744657`. The [manifest](../../../src/lessons/sha256.json)
records the exact payloads. No changes to the onboard loader were needed.

On macOS the JavaScript client ran in Node with the WebAssembly packet
encoder and a local serial transport using termios in place of the browser
picker and streams. A 1200-baud DTR transition from Diretta App entered
the loader. Both RAM variants passed HELLO, image transfer, FINISH and
serial greeting and echo. The test transport had to handle short writes
and toggle DTR after setting raw mode to observe the greeting. The saved
blink-and-echo application returned 1,024 bytes intact after cycling power.
Blink frequencies were configuration values and were not measured.

The built Astro pages ran in Chrome with simulated Web Serial and WebUSB
devices. Checks covered the two speeds, RAM, cancellation before a flash
write, confirmed flash, serial echo, Chiare's on/off commands and a browser
with neither API. Run the [automated tests](../../../../web/test/loader.test.js)
with `node --test web/test/*.test.js`.

## Physical Web Serial test

The production Astro site ran on localhost in Chromium 130.0.6723.191
through Electron 33.4.11 on macOS. The test used Electron's serial picker
callback to select the physical USB port and disabled Bluetooth discovery
in the test browser. The page used native Web Serial streams and the
shipped WASM for all transfers. No serial bridge or simulated device was
involved.

1. Connect Diretta App. The 1200-baud reset changed the port identity
   even though the macOS device path stayed the same. Reopening the
   original port raised `NetworkError`.
2. Choose Diretta Loader on the second picker request. Both the 1 Hz
   and 2 Hz lessons completed Run in RAM, including FPGA transfer and
   loader verification. Neither run needed a physical reset.
3. Open serial on Diretta App. Asserting DTR once gave one greeting per
   session. Pulsing it low first had caused duplicate greetings. Both
   lessons echoed a fresh random string in the page's serial monitor.
4. Power-cycle the board. The previously saved application returned
   and echoed a new message through the same browser monitor.

## Standalone Google Chrome

Chrome 159.0.8154.113 on macOS ran the local production build at
`44b486a` against a physical Diretta. The native serial picker was used
three times. Selecting Diretta App triggered the 1200-baud reset.
Selecting Diretta Loader allowed Run in RAM to upload and verify the
2 Hz program and FPGA circuit. Selecting Diretta App again opened the
serial monitor, which displayed one greeting and an exact echo of a
fresh UUID-tagged message. No button press was needed. After a power
cycle, a separate serial check verified the saved application still
echoed a new message.

Direct WebUSB interface claims, a browser flash write and a physical
Chiare serial session remain unverified. Only use Save on a board
whose saved project can be replaced.

## USB product rename, 2026-12-22

The loader now appears as `Diretta Boot` and the running application
as `Diretta`. The earlier names above describe the original tests.
The four rebuilt lessons use 6,548 bytes for RAM and 4,320 bytes for
flash. The reviewed 1 Hz and 2 Hz circuits are unchanged.

After updating the [physical board](diretta-usb-loader.md#usb-picker-names-2026-12-22),
we used the JavaScript and WASM client in Node with the local serial
transport on macOS. Both RAM lessons passed reset, handshake, transfer,
verification, the greeting and a USB echo. Both enumerated as `Diretta`.
A paired cold boot restored the saved 1,024-byte echo test. Flash lesson
packets passed simulated verification. The renamed lessons have not been
retested in Chrome's native picker.
