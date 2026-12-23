# Diretta browser compiler test, 2026-12-22

Chrome 159.0.8154.113 on Apple silicon macOS compiled an edited Arduino
sketch offline in the [IDE](../../../../app/README.md). The connected Diretta
ran the result, answered `?` with `Diretta offline 42` and echoed 88 bytes.
The original blink-and-echo program and FPGA circuit are back on the board.

| Board and boot | Rust | Embassy | Arduino | MicroPython | Weirdo and templates | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| Diretta AG32VF303KCU6, ag32-usb flash | Precompiled runtime only | No browser build | Experimental, physical upload passed | No browser build | Fixed Arduino profile, shared AG32 ELF checks, native FPGA build | 1200 baud from the edited sketch and delivery of the saved pair passed |
| Diretta SRAM and other AG32 boards | Existing CLI | Existing CLI | Existing CLI | Existing CLI | Same image checks moved to a shared module. No browser profiles | Unchanged |
| Chiare internal flash | Existing runtime object | No browser build | Offline browser regression passed | Unsupported | Existing starter and image checks, separate SDK pack | Simulated USB regression and [prior hardware check](chiare-browser-compiler.md) |
| Other CH32 boards, Aria and D121 | Unchanged | Unchanged | Unchanged | Unchanged | No new profiles | Unchanged |

## What ran

1. Prepare the compiler pack. The CLI generated the USB serial and D2 circuit
   from the [project configuration](../../../../web/compiler/diretta/weird.toml).
   Compile the [starter](../../../../web/compiler/diretta/src/main.cpp) and
   replace `Hello from Diretta` with `Diretta offline 42`. Both RV32IMAC
   images were 9,024 bytes with entry at `0x8001d000`. The browser worker
   measured 458 ms and 100 ms respectively after tool initialization.
2. Verify the existing application with a 1,024-byte echo. Use a RAM-only
   diagnostic to read the entire 256 KiB flash twice. Compare the two reads,
   check the commit record and payload CRCs and compare the program, circuit,
   bootloader and USB circuit with the saved backup before writing.
3. Reload the production IDE offline. Create a Diretta project and repeat
   the edit. Check the two downloads against the worker hashes. Chrome ran
   the actual IDE, loader handshake and Wasm protocol. A test bridge bound
   the port to the physical Diretta and passed serial bytes and DTR commands.
   It replaced the browser picker and serial driver for this test.
4. The 1200-baud reset entered Diretta Boot. The test harness cut the first
   transfer short at 45 seconds. The loader remained available. Select
   Diretta Boot, perform a fresh handshake and explicitly confirm the pair
   again. The loader verified the complete transfer in about 48 seconds.
   Check the edited reply and echo at 115200 baud.
5. Re-enter at 1200 baud and restore the saved pair through the web uploader.
   Repeat the two flash reads. Both payloads, the commit record, bootloader
   and USB circuit matched exactly. Only 824 bytes in unused application
   space at offsets `0x1f000` through `0x1f33b` differed after replacing
   the longer test program. Cycle power on the physical USB port and verify
   a 1,024-byte echo from the saved application.

| Artifact | SHA-256 |
| --- | --- |
| Browser starter | `79c5d12b62e04c7285ba520d199a07310eec01363f9fd99327160dee1f66ac26` |
| Edited program | `7ae99cd1e18f3652da4c01318ee4d79c754b73d8c6ea7e123d4a5b874d52cf07` |
| Paired FPGA circuit (99,944 bytes) | `802ae3bb6411a68142f3d02d427f54ab77a66b98c824b9639f8178f845ee5bf8` |
| Restored program (4,136 bytes) | `b266a55fc75b01d35088018bd5efdd4f2c47768c3379108fa82f4efe5f7c0627` |
| Restored FPGA circuit (99,944 bytes) | `611d61b20a05bccac5d17ab6b013ec6b0c82345e0eff3bdd45276a92785e2526` |

The [browser regression](../../../../app/test/browser.test.mjs) uses simulated
serial I/O and checks that the confirmed bytes match the downloads. Native
browser picker behavior, physical D2 timing and a cold boot of the edited
sketch still need qualification. The browser does not synthesize FPGA designs.
