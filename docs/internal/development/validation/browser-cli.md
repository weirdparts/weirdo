# Browser CLI validation

The desktop executable and the [browser entry point](../../../../crates/weirdo-core/src/browser.rs)
use one Clap definition. The Rust Wasm module has no host imports. It reads
a snapshot and returns text, a proposed edit or a request for a platform
operation. The IDE owns file handles, network requests, workers and USB access.
Shared help includes commands that need a desktop backend. The browser reports
the missing prerequisite before opening hardware.

## Runtime and recovery impact

| Board and path | Browser status | Recovery boundary |
| --- | --- | --- |
| Chiare CH32X035G8U6, Arduino | Experimental C++ builds with the pinned core and IRQ profile. Checked application ELF import, ROM upload, serial, layout and option-byte inspection. | The 60 KiB application limit stays in place. Explicit erase also clears the 2 KiB data area. The WCH ROM loader remains available with BOOT. No option-byte writes. |
| Chiare, Rust and Embassy | Experimental browser builds for CH32X035G8U6 flash. Both use the native startup and USB stack. The ELF checker verifies the executor identity and recovery symbols. | Both passed USB echo after a port power cycle and returned to the WCH loader at 1200 baud. Manual BOOT remains untested with these images. |
| Chiare, MicroPython | Unavailable on this board. | No new boot path. |
| Diretta AG32VF303KCU6, Arduino | Experimental C++ builds and checked flash imports with the fixed USB serial and D2 circuit. | Review both payloads. Application erase preserves Diretta Boot. |
| Diretta, Rust and Embassy | Experimental browser builds for AG32VF303KCU6. Rust uses IMAC, USB SRAM or application flash and the USB-only circuit. Embassy uses IMC, application flash and the USB and D2 circuit. | Rust ran in RAM and in flash. Embassy passed USB echo after a port power cycle. Both returned to Diretta Boot at 1200 baud. Double-tap recovery remains untested with these images. |
| Diretta, MicroPython | Experimental frozen-source builds and packed ELF import. The native checker splits the program and VM around the loader record. No writable filesystem. | Both payloads come from one ELF. The loader record is excluded. |
| Aria CH572 | Manual BOOT identification only. All runtime builds and writes remain unavailable. | No erase, upload or option-byte commands. |
| Custom profiles, D121 and other boards | Standalone board definitions can be checked. Native build and recovery paths remain separate. The effective browser configuration must match an installed SDK. | No new device support or layout changes. |

The browser uses the same board wiring, startup code, C ABI and persistent
layout as the native toolchain. Rebuild the compiler pack after an ABI change. Neither supported USB loader provides a full flash
backup. The erase command requires `--yes`, a matching loader and a separate
confirmation. A failed transfer never triggers a second write.

## Editable configuration

The IDE stores the board and runtime with the draft. An incomplete edit
cannot switch the target. [Configuration validation](../../../../crates/weirdo-core/src/browser/config.rs)
uses the desktop project parser and snapshot resolver in WebAssembly.
It compares the selected environment and resolved hardware with the packaged
starter. The CLI checks compatibility before requesting compiler inputs,
a local ELF, an upload or an erase. External linker and HDL sources still
require the desktop resolver. Library commands update the selected
environment in place and retain the other environments' lock entries.

The CLI tests compare renamed environments against the native resolver and
exercise overrides, syntax errors, source paths and lock updates. Offline
Chrome tests edit both TOML files, verify a compatible build, change the
console settings, check that upload is unavailable, export a broken draft
after reload and repair it. No physical device is required for these tests.

## Runtime picker

The IDE packages the four Rust and Embassy starters from `weirdo init`.
The offline Chrome tests check project switching, source edits, folder
round trips, SDK inclusion and ZIP export. The CLI comparisons cover
`board config`, `board linker`, compiler inputs and upload modes.

On 2026-12-22, each of the four ZIPs exported from offline Chrome matched
all 586 files from a fresh desktop `weirdo init` byte for byte. All four
built with desktop `weirdo build`. Chiare used 19,232 flash bytes
for Rust and 23,260 for Embassy. Diretta used 6,100 SRAM bytes for Rust
and 7,620 flash bytes for Embassy. The desktop builds generated both
Diretta FPGA images. No device was programmed during this check.

## Browser Rust compiler

[Packaging](../../../../web/compiler/rust/pack.py) builds core and
compiler_builtins with the checksum-pinned Wasm compiler for each ISA.
It captures native Weirdo linker inputs for the four starters with a
[board runtime](../../../../web/compiler/rust/runtime.rs) in place of
the application. The temporary link uses a placeholder for browser_main.
Only the relocatable object with that symbol undefined, linker scripts,
matching bindings and the appropriate fabric image enter the profile.
No starter machine code enters the runtime object.

In Chrome the [Rust driver](../../../../app/src/rust.js) runs rustc
and its LLVM helpers in workers sharing one memory and a fresh WASI
filesystem per compilation. An [attribute expander](../../../../web/compiler/src/expand.rs)
uses syn to translate the supported entry and task signatures. The
application owns each pinned future. Native Embassy TaskStorage drives
the poll callback and supplies wakeups. Only C-compatible values cross
between compilers. The SDK starts the board and USB before entering
application code. The browser does not run arbitrary Cargo build scripts
or proc macros. Custom packages and board profiles remain desktop-only.

The offline Chrome test compiles all four starters, changes source via a
second module, compares binaries and checks diagnostics and stale upload
invalidation. It also builds both Chiare LED examples in the HAL guide.
For a CPU check, install the same Python packages as the MicroPython test
below and run this command from `app` after the production build.

```sh
WEIRDO_TEST_RUST_VM=python3 node --test --test-name-pattern='Rust and Embassy compile' test/browser.test.mjs
```

The [emulator](../../../../web/compiler/test_rust.py) starts the Diretta
Embassy executor in the Chrome-built ELF. It checks the USB echo, both
D2 levels and a wake through the executor. Clock, GPIO and USB calls are
stubbed. This bypasses startup and cannot establish physical timing,
interrupt behavior or recovery. Other boards, custom configurations,
Arduino and MicroPython keep their existing runtime paths.

### Offline Chrome artifacts on 2026-12-22

These are the unedited starters from one production pack. Digests cover
the downloaded binary and, separately, its paired FPGA circuit. Rebuilding
the pack can change placement or compiler inputs. The test logs the new
program hashes on each run.

| Starter | Bytes | Program SHA-256 | FPGA SHA-256 |
| --- | ---: | --- | --- |
| Diretta Rust | 6,056 | `e1df37672777000ae4e9f54026c55dbcabe11ebc221d185ac77d645bd0640813` | `0200023cc8831d18202a5fb7a1133361afb9a2e586203f492f49ca87ab8843a9` |
| Diretta Embassy | 11,020 | `fa839e1a9542040eb2db8d9725c5dd1e83762d96cd6f3367477c127019b0816d` | `db459012018cec84465af00be39502b471a149f9f29bb285c59afacd7c609d07` |
| Chiare Rust | 21,632 | `ea4bf77191844b85c96e397ae0da6e538a846531be5262e2278e4d16e18034f1` | n/a |
| Chiare Embassy | 26,744 | `5b165b1253283d51fac02ca51d56b24aebf6409d4b1e7509aba0d8a8ef0e3ebe` | n/a |

The folder test also cancels a Rust build, recompiles successfully and
rejects a locally changed build script without opening a device.

### Physical Rust and Embassy tests

On 2026-12-22, offline Chrome reproduced the four starter binaries above
at `2e948db`. The [Diretta](../../../../web/index.js) and
[Chiare](../../../../web/chiare.js) uploaders ran under Node with the
production Wasm protocol and host serial and USB adapters. This exercised
real loaders and boards. Chrome's permission dialogs were outside this test.

At 115200 baud, each echo test compared random payloads of 1, 8, 63, 64,
65, 128, 256 and 1,024 bytes. Power cycles switched off the board's
individual hub port for two seconds. On Diretta's hub, switching only the
USB 2 side left a RAM diagnostic running. Switching both USB 2 and USB 3
on that physical port restarted the saved program. The Embassy test was
repeated with both sides switched off.

- **Chiare** verified both flash writes in the WCH ROM. Rust and Embassy
  each echoed every payload immediately after upload and after a power cycle.
  Each accepted a 1200-baud reset for the next upload. After restoring the
  [tutorial sketch](../../../src/lessons/chiare.bin), the five commands
  `s f 0 1 s` returned the expected D1 states before and after a power cycle.
- **Diretta Rust** enumerated over USB in RAM, stayed silent as expected
  and accepted a 1200-baud reset. To distinguish application execution from
  USB startup, a second Chrome build read up to 64 bytes at a time and
  XORed each byte with `0x20` before replying. All eight replies matched.
  This 6,464-byte RAM build used the same USB circuit and also accepted
  a 1200-baud reset.
- **Diretta Embassy** passed the echo test before and after a power cycle.
  A 1200-baud reset allowed a RAM reader to inspect flash. Two complete
  reads agreed. The saved program and circuit matched the Embassy hashes
  above, and the loader and its own USB circuit matched the pre-test backup.
  The physical D2 blink period was not measured.

Restoring Diretta's shorter program left test bytes beyond its declared
length. Restoring the affected application sectors from the backup and
then writing the original pair restored the original length and CRC.
Two final reads matched all 262,144 pre-test bytes. The saved program
echoed 1,024 bytes after a full port power cycle.

### Persistent Rust and MicroPython on Diretta, 2026-12-22

The physical setup and offline compiler workflow were the same as above.
The browser now packages a second bare Rust SDK using the desktop
`ag32-usb` layout. Its image checker verifies the USB-only circuit profile,
entry point and load addresses. No loader or HAL changes were required.

| Target | Rust | Embassy | Arduino | MicroPython | Weirdo and templates | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| Diretta Q32, USB flash | Edited XOR program passed all eight lengths before and after a full power cycle | Unchanged | Unchanged | REPL arithmetic and imported module passed before and after a full power cycle | Rust RAM stays the default. Flash requires explicit boot selection | Both returned to the loader at 1200 baud. Manual double-tap pending |
| Chiare and custom boards | Unchanged | Unchanged | Unchanged | Unchanged | No new layouts | IDE loader lock shared across boards |

- Rust program, 6,252 bytes, SHA-256 `b8a1871f5636ab5aed4ce77b1a4da2b996a4a0726ae2f7d19ff37fdedff0f8a2`.
  USB circuit SHA-256 `67a2005c3cecc68554ecdd2f7f21c56a196c70338c14a76b628d7e4eaedd87f9`.
- MicroPython program SHA-256 `f8b2dd127edd224581d72be602b85303f453318f671def473aae5c9fc247968f`.
  VM SHA-256 `76ae8a8319e6500f435d1752bb132c34ac8777b6d39c026a4927edeef515ea81`.
  The REPL returned `47083` for `239*197`. Ctrl+D ran the frozen helper and
  main again, printing `42` and `hello from python`. Two full reads confirmed
  both payloads and the unchanged loader pair.

After each test, the restored 256 KiB flash matched the original snapshot
byte for byte. The original application echoed 1,024 bytes after power cycling.

### Chrome picker and RAM handoff

Desktop Chrome on macOS reloaded the production app offline and built
an edited 6,464-byte Diretta Rust image. The user selected Diretta,
Diretta Boot after the 1200-baud reset, then Diretta for serial. The IDE
verified the RAM upload. Sending `diretta` in Serial returned `DIRETTA`.
After power cycling, the original flash program echoed 1,024 bytes.
The cross-tab regression uses a simulated WCH loader and two pages in
one browser context. The second page never opened the chooser until
the first canceled its confirmation.

## Reproduce

Build the native executable and follow the [IDE setup](../../../../app/README.md#run-locally).
The CLI comparison alone needs Node 24, the Rust toolchain and the Wasm target.
It does not require the compiler pack, Chrome or a connected device.

```sh
cargo build --locked -p weirdo
rustup target add wasm32-unknown-unknown
cd app
node build-cli.mjs
node --test test/cli.test.mjs
```

The [CLI fixtures](../../../../app/test/cli.test.mjs) compare command help,
invalid arguments, board resolution, PIOC output and desktop reads of
browser-created library locks. The [Chrome suite](../../../../app/test/browser.test.mjs)
uses the production build offline and synthetic USB and serial devices. It
exercises cancellation, draft edits, compilation, linking, review and transfer.
The tests never select a physical device.

Two optional tests take paths to native ELFs. Set `WEIRDO_TEST_RAM_ELF` to
the Diretta Rust `app` built for `ag32-usb-sram` with the starter USB core
and a `lights` GPIO core on IO18. Keep `app.bin` beside it. Set
`WEIRDO_TEST_PYTHON_ELF` to a Diretta MicroPython build's `micropython`,
beside `micropython.bin` and `micropython-vm.bin`. Run `pnpm test` in
`app` after `pnpm build`. The tests compare the transmitted payloads with
those native files and reject each executable in the opposite mode.

### Execute the browser-built Python image

The Python pack keeps the native MicroPython runtime and interned string
pool. It gives the placeholder module tables local linkage. GNU as emits
the project names, lengths and UTF-8 content using MicroPython’s frozen
source format. GNU ld discards the placeholder tables and relaxes RISC-V
calls to fit the existing VM slot. The browser checks both segments using
the native image validator. The interpreter compiles source at startup.
This differs from the desktop `mpy-cross` bytecode path in space usage,
startup cost and when syntax errors are reported.

To run the optional [CPU check](../../../../web/compiler/test_vm.py), use
a Python environment with `unicorn==2.1.4` and `pyelftools==0.33`. From
`app`, after building the production app, run the following command.

```sh
WEIRDO_TEST_PYTHON_VM=python3 node --test --test-name-pattern='offline Diretta MicroPython' test/browser.test.mjs
```

The test passes the edited, offline Chrome build to the emulator. It
initializes ELF memory, GP and SP, enters `weird_foreign_main`, stubs
console opening, output and polling, and checks the output and entry to
the friendly REPL. It skips hardware initialization, USB and FPGA startup.

## Evidence and remaining work

The imported desktop Rust fixture yielded 6,100 bytes identical to the native SRAM program.
The browser pairs it with the 99,944-byte circuit in its pack. A separately
placed desktop circuit differed in bytes. The MicroPython fixture yielded
the native 36,864-byte application and 99,944-byte VM. A separate offline
Chrome run compiled and linked Arduino_CRC32 1.0.0 from the cached Arduino
index and matching ZIP. A new Chrome build with two Python files ran
in the RISC-V emulator, imported `helper.py`, printed `42` and
`hello from python`, then reached the REPL. The oversized source fixture
failed before upload.

These checks cover the bytes and simulated device exchanges. Physical tests
still need to verify RAM handoff, packed MicroPython startup, erase and loader
re-entry after reset and power cycling. Preserve the independent recovery
routes during testing. Full Cargo builds, arbitrary procedural macros,
MicroPython bytecode generation and custom FPGA designs remain open. See the
[toolchain plan](../browser-ide.md#toolchain-work-and-proof-points).
