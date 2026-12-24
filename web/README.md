# Weirdo Web

A browser client for Diretta’s USB loader, Chiare’s WCH ROM loader and USB serial consoles.
The [Diretta tutorial](../docs/src/content/docs/boards/diretta.mdx) runs
a prebuilt program and an FPGA circuit locally. It does not compile Rust or
Verilog in the browser. The [Chiare tutorial](../docs/src/content/docs/boards/chiare.mdx)
installs a prebuilt Arduino sketch over WebUSB and controls it over serial.
This upload is experimental. The [hardware test](../docs/internal/development/validation/chiare-web.md)
verified automatic reset, upload and serial controls in Google Chrome
on macOS and in Chromium through Electron. The
separate [keyboard example](../docs/src/content/docs/examples/index.mdx)
uses serial only with a CLI sketch.

For Aria, call `await identifyAria()` from a button click in a WebUSB browser.
It opens the WCH picker, asks for the chip model, closes the connection and
returns `'CH572'` on a match. It cannot distinguish PCB revisions. This
experimental check has only been tested with a simulated loader. Aria has
no browser uploader.

## Serve the library

Serve over HTTPS or localhost. Keep a terminal path for browsers without a
device API. Import [index.js](index.js) from a bundler that resolves
`new URL(..., import.meta.url)`, or serve it alongside `chiare.js`, `wch.js`, `transport.js` and
`weirdo.wasm` as ES modules.

Call `choosePort("diretta")` or `choosePort("chiare")` directly from a user
click. The picker filters for Diretta and Diretta Boot (`16d0:1601`) or
Chiare (`16d0:1600`). The WCH ROM has its own USB identity. The browser asks which
device to share. [Web Serial](https://developer.chrome.com/docs/capabilities/serial)
is the first choice for CDC ACM ports. With only [WebUSB](https://developer.chrome.com/docs/capabilities/build-for-webusb/)
available, the OS must let the browser claim the control and data interfaces.
An available API alone doesn't guarantee that the port can be opened.

## Diretta

```js
import { capabilities, choosePort, enterLoader, identify, upload, verifiedAsset } from './index.js';

const { serial, usb } = capabilities();
connect.hidden = !serial && !usb;
connect.onclick = async () => {
    const link = await choosePort();
    try {
        await enterLoader(link);
        await identify(link);
        const program = await verifiedAsset(lesson.ram.url, lesson.ram.sha256);
        const fabric = await verifiedAsset(lesson.circuit.url, lesson.circuit.sha256);
        await upload(link, { mode: 'ram', program, fabric }, fraction => {
            progress.value = fraction;
        });
    } finally {
        await link.close();
    }
};
```

Here `lesson` supplies the files and SHA-256 digests from a trusted build.
Use a RAM-linked program with `ram`. Only offer `flash` with a flash-linked
program and an explicit replacement confirmation. A successful FINISH
means the board verified both payloads. A lost response is an unknown
outcome. Never retry a flash write automatically.

Only select Diretta for uploads. The development VID and PID are shared.
Web Serial omits the USB product name, so connecting for upload performs
the 1200-baud reset on the selected port. The WASM client checks the
loader reply, device ID, sequence and checksum before sending an image.
If the port changes, ask the user to select Diretta Boot again and call
`enterLoader(link, { restart: false })`. The library never switches to
another authorized board on its own.

After a verified upload and reset, call `await returningPort(selected)` with
the application port the user chose. It never prompts. It returns a fresh
link only for the original Web Serial port or an unambiguous matching
WebUSB application. If it returns nothing, offer **Open serial** and call
`choosePort` from that click. Manual WCH recovery has no application port.

For serial output, call
`link.open(115200)`, then `link.dtr(true)`. Use `link.read()` and
`link.write(bytes)` with Uint8Array data. Close in a finally block, including
on errors. The [tutorial controller](../docs/src/components/board-lab.js)
shows reconnect handling, a bounded text log, and flash confirmation.

## Chiare

Uploads require `capabilities().usb`. Chrome asks for separate permission
to use the running sketch's serial port and the WCH loader. A serial port
alone can control an installed sketch.

- **Running Weirdo sketch.** When Web Serial is available, call
  `const port = await choosePort("chiare")` on **Connect Chiare**. Choose Chiare
  carefully because Diretta shares its USB IDs. Keep the port closed.
  On a second click, **Start loader**, call
  `const session = await chooseChiare({ restartFrom: port })`.
  This opens the USB chooser and restarts the selected board at 1200 baud.
- **First upload or recovery.** On **Use BOOT**, call
  `const session = await chooseChiare()`. Hold BOOT while connecting
  Chiare, then release it. This path needs no serial port.

1. Choose the WCH device promptly. On the tested board the loader waited
   about ten seconds for the first command. The library checks for
   CH32X035G8U6, validates the UID and rejects protected flash.
2. Keep the returned session open while asking the user to confirm
   replacement. Call `await session.close()` on cancellation or error.
3. After confirmation, load the reviewed `chiare.bin` with
   `verifiedAsset` and call `await session.upload(image, progress)`.
   The upload rechecks the chip identity on the same device, limits
   erasure to the required 1 KiB pages (minimum eight, maximum 60),
   programs and verifies the padded image, then requests reset.
   The session closes after one attempt. A false `resetAcknowledged`
   means the ROM verified the bytes but the app may need a manual reset.
4. Open serial separately, selecting Chiare. The
   [lesson](tutorial/chiare.cpp) accepts `s` and `f` for one and two
   blinks per second, and `1` and `0` for on and off. These changes
   last until reset and do not write flash.

The [browser implementation](chiare.js) uses the [WASM encoder](src/chiare.rs)
because the CLI’s native, synchronous ISP helper cannot run in WebUSB.
No option-byte writes or automatic unprotection are supported.
See the [test record](../docs/internal/development/validation/chiare-web.md).

## Build and test

From the repository root, using the pinned Rust toolchain and Node 24 or newer:

```sh
rustup target add wasm32-unknown-unknown
sh web/build.sh
node --test web/test/*.test.js
sh scripts/check-docs.sh
```

The checked-in WASM keeps the static site build independent of Cargo.
The tests run it against an independent packet decoder and simulated
browser transports. [The Rust module](src/lib.rs) uses the same
[packet and image definitions](../crates/weird-flash-protocol/src/diretta.rs)
as the loader. Keep its size limits in sync with the
[Diretta layouts](../crates/weird-board-config/src/ag32.rs).

The switch and Embassy lessons each ship a flash program and its matching
`-lights.bin` circuit. For MicroPython the second slot contains the VM,
and the first contains startup code and compressed logic. Keep each pair
together. All three require confirmation before a flash write. The Python
console sends a carriage return after each line and supports Ctrl-C and Ctrl-D.
See the [hardware checks](../docs/internal/development/validation/diretta-runtimes.md).

To refresh the examples, build the CLI and run the generator on a supported
host with the managed FPGA tools available. No device is opened.

```sh
cargo build --locked -p weirdo
WEIRDO="$PWD/target/debug/weirdo" python3 web/tutorial/build.py
node --test web/test/*.test.js
```

Review the changed [lesson digests](../docs/src/lessons/sha256.json) and
test on the board before publishing. Placement can vary between builds.
The browser checks the digest of each downloaded file against the bundled
manifest. This detects mismatched assets, not a compromised site.
