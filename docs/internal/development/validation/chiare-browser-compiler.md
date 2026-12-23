# Chiare browser compiler proof, 2026-12-22

Chrome 159.0.8154.113 on Apple silicon macOS produced a new RV32IMC image
from edited C++ with networking disabled. The connected Chiare ran that image
and returned the edited response. The original published lesson was restored.

| Board and boot | Rust | Embassy | Arduino | MicroPython | Weirdo and templates | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| Chiare CH32X035G8U6, WCH ROM, internal flash | Existing runtime object only | Not affected | Hardware passed for the edited lesson | Unsupported | Fixed Arduino profile, existing board identity and ELF checks | Normal boot after both uploads and 1200-baud re-entry passed. Independent BOOT and cold power cycle pending for this build |
| Other CH32 packages, Diretta, custom AG32, Aria and D121 | Not affected | Not affected | No browser compiler enabled | Not affected | Existing CLI behavior unchanged | Not affected |

## Method

1. Prepare the [compiler pack](../../../../app/README.md). The SDK captures
   the same board and USB config as the [Chiare lesson](chiare-web.md).
   No prelinked sketch remains in the archive.
2. Load the worker, go offline and compile [the original sketch](../../../../web/tutorial/chiare.cpp).
   Replace only the string `D1 on` with `POC42` and build again. The two
   checked flash images were each 25,888 bytes. The first compile took 522 ms
   and the edit took 130 ms in this run, excluding tool download and worker
   initialization. These are individual measurements.
3. Run the [web uploader](../../../../web/chiare.js) with a PyUSB test adapter
   on bus 1, hub 1, port 2. Check the device, protection status and UID before
   the one approved write. The test adapter transports packets only. Compilation
   ran in Chrome. Use a serial test at 115200 baud, request loader re-entry
   at 1200 baud, restore the published tutorial, then repeat the serial checks.
   The [capture](chiare-browser-compiler.log) includes both transfers.
4. Repeat in the [production IDE test](../../../../app/test/browser.test.mjs)
   after an offline reload. The downloaded binary matched the hardware-tested
   edited image. Device selection and transfer in this IDE test were simulated.
   A complete physical upload through the IDE's native browser pickers remains
   unverified.

| Artifact | SHA-256 |
| --- | --- |
| Browser build of original lesson | `16161a034dff0283dfc4bde42ecbb2fd67605848e40f9ba683d3c2f2df86d85b` |
| Browser build with edited reply | `7b25106dee5cab41cf487d91371cc7989edb2eea89c2d6370f43ec857ced0bf2` |
| Edited ELF | `fcaab54af6b92376f98953b0651f35133885bc8289f2c4652c2503d5175f378c` |
| Published lesson restored to flash | `9d58af33260d06a400a137a27d8352ba6c0971603249922d213d1ef6ae9f458f` |

The web compiler uses GCC and GNU ld while the CLI uses other native tools.
The relevant comparison is the same layout, verified identity, working USB
and application behavior. The browser and native images differ byte for byte.
