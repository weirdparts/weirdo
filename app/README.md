# Weirdo

Build Arduino, Rust and Embassy projects for Logica and Diretta, or try
MicroPython on Diretta. Rust, Embassy and MicroPython builds are experimental.
No source goes to a compiler service. The generated pack contains the compiler,
assembler, linker, Arduino headers, Weirdo runtime objects and ELF checker.
See the hardware records for
[Logica](../docs/internal/development/validation/logica-catalog.md#physical-logica)
and [Diretta](../docs/internal/development/validation/diretta-browser-compiler.md)
for the tested configurations. The [product proposal](../docs/internal/development/browser-ide.md)
covers the wider design.

## Desktop app

[Download Weirdo](https://docs.weirdware.net/start/install/#desktop) or
choose **Get Weirdo for desktop** on the [browser welcome screen](https://app.weirdware.net/).
Weirdo 0.1.2 builds all seven starters and custom Diretta FPGA circuits on
macOS, Linux and Windows x64. Windows builds run locally without WSL. Stay
online for the first build so Weirdo can download the tools for your board.

The [Tauri app](../docs/internal/development/desktop-ide.md) uses the same
workbench. Choose a parent folder when creating a project or use the default
**Documents → Weirdo**. **File → Show Project Folder** opens it in
the system file manager. For a custom board, choose a Rust starter and
check `boards/custom.toml` against your schematic. **Identify Aria** is
read-only. Aria uploads are unavailable.

Weirdo checks GitHub for a new desktop release on launch and every six
hours. To check manually, choose **Check for Updates…** in the **Weirdo** menu
on macOS or the **Help** menu elsewhere. If a new
version is available, select it in the status bar to return to Welcome.
Choose **Install … and restart** when you're ready. The app verifies the
download and its version before installing. The bundled CLI updates with
the app. A separately installed CLI has its own update process.

To use a
second drive, launch with `WEIRDWARE_PROJECTS` set to an absolute folder
for new projects and `WEIRDO_HOME` set to a separate folder for tools.
**Open folder**
edits an existing project in place. **Import project ZIP** extracts a browser
export into a new folder. Open only projects you trust for builds, Git, the
terminal and device access. Their build scripts can run programs on your
computer. Project trust expires when the app closes.

Open **Terminal** and choose a shell for new tabs. Try `weirdo --version`
and `weirdo build`. Use **Find** to search the terminal history. To use the
bundled CLI in another terminal, choose **Install weirdo Command…** in the
**Weirdo** menu on macOS or the **File** menu elsewhere. Add the displayed directory to your PATH if needed. The launcher
points to the app's current location and leaves existing files alone.

Open **Problems** to jump to an error. Larger files load when opened.
If another program edits the same file, compare the two copies, choose
which one to keep for each file and apply the choices before building.

Use **Serial** for the board's console. Review the selected port and RAM or
flash destination before programming. The monitor pauses for an upload.
Leave **Open serial after upload** checked to connect when the program starts.
If Weirdo can't identify the returning board, select it again.
Close other Weirdo monitors for that device family before uploading.

Source Control uses the Git installation and credentials on your computer.
Select a changed file to compare it with the staged or committed version.

In **Assistant**, select the permissions and choose **Pair assistant**. Paste
the copied MCP configuration into a local client within five minutes. Keep the
pairing key private. One client can connect for up to an hour. **Revoke access**
or leave the project to disconnect. The client cannot type in the terminal.
Editing, reading the serial log and reviewing an upload require confirmation.
Only the person at the IDE can start the upload.

### Build from source

Use Python 3.11+, Node 24+, pnpm, the repository Rust toolchain, Git and
the native Tauri build prerequisites for your OS. On Windows, use `python`
in place of `python3` if necessary. In `app/`, run these commands.

```sh
pnpm install --frozen-lockfile
rustup target add wasm32-unknown-unknown
pnpm desktop:prepare
cargo test --locked --manifest-path src-tauri/Cargo.toml
cargo run --locked --manifest-path src-tauri/Cargo.toml --features custom-protocol
```

The development build can download missing tools on demand. To create a
local installer, run `pnpm desktop:pack`, then `pnpm desktop:check` and
`pnpm desktop:build`. Packaging on macOS uses Xcode 26 or newer to compile
the [layered app icon](src-tauri/icons/AppIcon.icon/icon.json). The bundle
also includes a full-size ICNS for older Macs.

The packer builds the supported starter set in a
dedicated store. The check repeats those builds from an empty store using
the packaged archives and Cargo in offline mode. Windows CI also builds
the Verilog guide for both RAM and persistent USB storage. Testing the
offline pack separately requires a clean store on each host.

For a larger scratch drive, use `python3 desktop.py pack --output /absolute/path`
and the same option with `check`. Supply that directory as a Tauri resource
mapped to `offline/` in place of [desktop.conf.json](desktop.conf.json).
Use `python3 desktop.py smoke` after the debug build to open a temporary
Logica Rust project, check the terminal, MCP permissions and Git, then build
the project. It performs no USB writes.

## Run the browser app locally

On a development Mac with the repository Rust toolchain, Python 3.11+, curl,
Node 24+ and pnpm, run the following from the repository root. The preparation
step downloads the managed Logica and Diretta tools as needed and builds the static pack.
Use `WEIRDO=/absolute/path/to/weirdo` if Cargo puts the CLI elsewhere.

```sh
rustup target add wasm32-unknown-unknown wasm32-wasip1
cargo build --locked -p weirdo
cd app
pnpm install --frozen-lockfile
pnpm prepare:compiler
pnpm build
pnpm preview --host 127.0.0.1
```

Open the printed address in desktop Chrome. Choose a starter or reopen a recent
project. Each compiler downloads on first use. Select **Download offline tools**
to cache the firmware compilers for all supported boards and wait for **Offline
ready**. Yosys and the FPGA tools download separately, about 45 MB, the first
time you build your own circuit. Use `pnpm dev` for hot reload on a separate port. The development server skips offline installation.
The origin, including the port, identifies the browser's draft storage.

Use `pnpm test` after `pnpm build` with Chrome installed. The tests start a
local preview on a free port. They disconnect the browser from the network,
edit real source, inspect the firmware and exercise simulated USB and folder
permissions. They never select a physical board.

## Choose a runtime

Click the project name at the top left and choose **New Logica project**
or **New Diretta project**. Pick a runtime, name the project and select
**Create**. You can also click the runtime under **Target board** to start
another project for the same board. The original stays in **Recent projects**.

| Runtime              | Boards             | Start editing  | Build          |
| -------------------- | ------------------ | -------------- | -------------- |
| Arduino              | Logica and Diretta | `src/main.cpp` | Browser        |
| Rust                 | Logica and Diretta | `src/main.rs`  | Browser        |
| Embassy (async Rust) | Logica and Diretta | `src/main.rs`  | Browser        |
| MicroPython          | Diretta            | `src/main.py`  | Browser        |

## Build Rust and Embassy projects

Choose **Rust** or **Embassy** in **New project**. Edit `src/main.rs` and
select **Build**, or type `weirdo build` in the terminal. Check **Problems**
for errors. You can add Rust modules next to `main.rs` and use `mod`
to include them. Try the [D1 blink program](../docs/src/content/docs/hal/logica.md#drive-an-output)
or [two-task example](../docs/src/content/docs/hal/embassy.md#give-each-task-its-own-device)
on Logica. In Diretta's Embassy starter, change both delays from `500`
to `250` to blink D2 twice as fast.

| Project | Upload command | What changes |
| --- | --- | --- |
| Logica Rust or Embassy | `weirdo flash` | Replaces the program in flash |
| Diretta Rust (default) | `weirdo run` | Runs in RAM with the USB circuit. Reset returns to your saved program. |
| Diretta Rust with **Build for flash** | `weirdo flash` | Saves the program and USB circuit across resets |
| Diretta Embassy | `weirdo flash` | Replaces the program and the USB and D2 circuit in flash |

For an existing Diretta Rust project, add `boot = "ag32-usb"` under
`[env.prototype]` in `weird.toml` to build for flash. Remove it to build for RAM.
Review the upload in **Serial**. Finish or cancel any loader session in
another IDE tab before starting one here. Both starters have run on
[physical Logica and Diretta boards](../docs/internal/development/validation/browser-cli.md#physical-rust-and-embassy-tests).
The browser compiles your code against a fixed
subset of the HAL. It includes the starter USB, delay, crash report and
LED APIs where present. Embassy supports timers and up to eight active
tasks including main, with one instance per task. Keep the entry and
task attributes in the same form as the starter. Keep task definitions
at the top level of a source file.

Use **Export ZIP** or **Save in new folder** for additional HAL APIs,
Cargo dependencies, build scripts or procedural macros. Both exports
contain the original Rust source, Cargo project and desktop SDK. Run
`weirdo build` in that folder. To reopen a folder for browser builds,
use the original SDK, Cargo manifest, Cargo configuration and build script.
The browser cannot check a desktop-generated `Cargo.lock`.

## Navigate the workspace

Use the **Go to file** box or press Ctrl+P (Cmd+P on Mac). Type part of a
filename, add a line and column such as `main.cpp:12:4`, type `@` to find a
symbol in the open file, or type `>` to find a command. Use the arrow keys and Enter to choose. Escape returns to
your previous editor or terminal.

In **Explorer**, click once to preview a file in an italic tab. Double-click
or edit it to keep the tab open. Drag tabs to reorder them. Middle-click
to close one. Use **Reopen Closed Editor** in the command palette to get
it back. A dot means the file has changes waiting to be saved to disk.

To add a file, select **New source file** next to **Explorer**. Type its
name under `src` and press Enter. Escape cancels. Right-click a file to
rename, duplicate or delete it, or to open it to the side. Select **Undo**
in the message to bring back a deleted file. The **New project** tab
also lets you switch back to your code before you finish choosing a board
and runtime.

Drag the sidebar or panel divider to resize it. Double-click to reset.
Hide the panel to give the editor more space. Your terminal stays open.

| Action                 | Windows and Linux  | Mac               |
| ---------------------- | ------------------ | ----------------- |
| Show commands          | F1 or Ctrl+Shift+P | F1 or Cmd+Shift+P |
| Show Explorer          | Ctrl+Shift+E       | Cmd+Shift+E       |
| Search project files   | Ctrl+Shift+F       | Cmd+Shift+F       |
| Go to line             | Ctrl+G             | Ctrl+G            |
| Toggle sidebar         | Ctrl+B             | Cmd+B             |
| Toggle panel           | Ctrl+J             | Cmd+J             |
| Toggle terminal        | Ctrl+backtick      | Ctrl+backtick     |
| Build                  | Ctrl+Shift+B       | Cmd+Shift+B       |
| Go to definition       | F12                | F12               |
| Go to symbol           | Ctrl+Shift+O       | Cmd+Shift+O       |
| Split the editor       | Ctrl+\             | Cmd+\             |
| Show problems          | Ctrl+Shift+M       | Cmd+Shift+M       |
| Next or previous error | F8 or Shift+F8     | F8 or Shift+F8    |

Choose **Help: Keyboard Shortcuts** in the command palette for the full list.
Change the build shortcut, word wrap and minimap in **Settings**. Cmd+Enter or
Ctrl+Enter also builds. If the browser takes a shortcut, use the command palette or the on-screen
control. The terminal keeps its Ctrl shortcuts for line editing and serial.

## Work on an Arduino sketch

- Edit `src/main.cpp`. The file button beside **Explorer** adds
  a file directly under `src`. Build with **Build** or Cmd/Ctrl+Shift+B.
  **Problems** jumps to compiler errors. Download ELF and binary from **Output**.
- Click the project name at the top left to create a project, reopen a draft,
  export a ZIP or save to an empty folder. **Open folder** expects an extracted
  Logica or Diretta project with its board file and sources. In folder mode use
  Cmd/Ctrl+S to write to disk. The editor caches drafts in IndexedDB as you
  type. Clearing site data removes the browser copy. Keep a separate backup.

## Edit the project configuration

Open `weird.toml` or the file under `boards/` in Explorer. The IDE checks
your edits as you type. Select an entry in **Problems** to jump to its
location. You can save a draft or export a ZIP even while fixing an error.

For example, to rename the active environment to `bench`, replace
`prototype` with `bench` in `default_env` and every `[env.prototype...]`
heading. If you have Arduino libraries, run `weirdo lock` in the terminal
to refresh the lock for that environment. Build with **Build** or
`weirdo --env bench build`. You can keep other environments in the same
file. The browser uses the default one.

The browser checks the resolved settings against its bundled SDK.
Comments, formatting, equivalent values and compatible overrides are fine.
Changing the memory layout, pins, USB settings, toolchain or FPGA cores
can require a different SDK. These changes stay in your files and block
browser builds and uploads until resolved. Export the ZIP to work with
desktop Weirdo. Use **New project** to choose a different board or runtime.

## Use the terminal

Open **Terminal** and type `weirdo` for the same help as desktop Weirdo.
The browser runs the shared Rust command parser in WebAssembly. The available
hardware and compilers depend on your project. Try
`weirdo board list`, then `weirdo build`. Compiler messages appear at the
prompt. **Output** keeps the build log and downloads, and **Problems** links
to the source. Press Ctrl+C to stop a build.

- `weirdo init blink --board diretta` creates a new browser project.
  Add `--runtime rust`, `--runtime embassy` or `--runtime micropython` to choose a different starter.
  `ls`, `cd`, `pwd`, `cat` and `open` work on the current project draft.
- `weirdo ports` lists devices already shared with the site. `weirdo info`
  checks a board in loader mode. Aria supports identification only with
  `weirdo --board aria info`.
- `weirdo monitor` sends keystrokes directly to the board. Ctrl+C closes
  the port. For a short read-only session, try `weirdo monitor --no-input --seconds 5`.
- `weirdo flash` builds the draft if needed and opens **Serial** for review.
  Choose the loader and confirm the replacement there. To review a local
  executable, use `weirdo flash app.elf` and choose that file in the picker.
  The browser checks its board and layout before offering an upload.
- On Diretta, `weirdo run app.elf` accepts a compatible USB SRAM executable
  up to 8 KiB of load data. Reset returns to the saved program. Ordinary
  Diretta executables use the bundled USB serial and D2 circuit. A packed
  MicroPython ELF supplies both the program and VM. Check both in **Serial**.
- `weirdo monitor --log serial.txt` downloads the captured bytes on exit.
  The monitor stops at 8 MiB when logging.
- `weirdo info flash` shows Logica's configured layout after identification.
  `weirdo option-bytes` reads its settings. `weirdo erase --yes` requires a
  second confirmation after identifying the loader. Erasing deletes the
  saved program and data. Neither USB loader can back up the whole chip.

Ghostty renders the terminal. The shell can access the open draft, files
you choose and devices you grant it. Use the desktop CLI for SWD operations,
bootloader installation and custom projects.

Press Up and Down to browse commands, Ctrl+R to search, Right to accept a
suggestion and Tab to complete commands or paths. Ctrl+L clears the screen.
The last 100 commands stay in this tab across reloads, separately for each
project. Use `history -c` to forget them. Serial input stays out of history.

## Add an Arduino library

Try a small C++ library in the terminal.

```sh
weirdo add Arduino_CRC32@1.0.0
weirdo tree --locked
weirdo build
```

The first command downloads the Arduino index and checks the ZIP against its
SHA-256 entry. Add `--offline` to use cached downloads only. A direct
`--url` takes a trusted HTTPS ZIP and bypasses registry verification.
For a local library, put `library.properties` and `src/` inside
`libraries/Blink/` and run `weirdo add Blink --path libraries/Blink`.

The IDE copies selected sources into the draft and records editable paths in
`weird.toml`. Registry dependencies with exact or unspecified versions become
path declarations too. Use the desktop resolver for complex constraints.
The browser accepts UTF-8 C++ sources and headers under each library's `src/`.
After changing metadata, run `weirdo lock`, then `weirdo sync --locked --offline`.
A build never downloads a missing library. Save or export the whole project,
including `weird.lock` and `libraries/`, to continue on desktop.

`weirdo remove Arduino_CRC32` stops linking the library and keeps its files.
`weirdo cache prune` clears cached library downloads and keeps project files
and the offline compiler.

## Run a Logica PIOC program

Run **PIOC: New Program** from the command palette in an Arduino project. It adds
`src/wave.rs`, and the sketch includes it as `wave.pioc.h`. Assembly works the same way:
`src/led.asm` becomes `led.pioc.h`. Rust and Embassy projects on Logica can't use the PIOC
in the browser yet.

To write a header yourself, run `weirdo pioc asm src/led.asm -o src/led.h`.
`weirdo pioc asm src/led.asm --format bin -o led.bin` downloads a binary.
`weirdo pioc disasm led.bin` can read it during the same terminal session.

## Program Logica

Choose **New Logica project** or open a project from
`weirdo init blink --board logica --runtime arduino`. D1, BOOT and USB serial
are already configured in `boards/logica.toml`.

- Use **Connect** to select Logica's running serial port. **Serial** opens the
  monitor. Send `s`, `f`, `0` or `1` to the starter. Close serial before uploading.
- **Flash…** opens the programming controls. With the Logica port selected,
  use **Start loader** and choose the WCH USB device promptly. For manual
  recovery choose **Use BOOT**, then hold BOOT while connecting the USB cable.
  Confirm replacement only on the intended Logica. Programming erases the
  previous sketch and USB cannot back it up. Weirdo reopens the same
  application port after verification when possible. If you used **Use BOOT**,
  select **Open serial** and choose **Logica**. See [Weirdo Web](../web/README.md) for picker behavior.

## Program Diretta

1. Click the project name at the top left and choose **New Diretta project**.
   Select **Arduino** and click **Create**. The starter blinks D2 twice a second. Change `halfPeriod` to `500` for one
   blink a second. Select **Build**. You can download the program and its
   matching **FPGA circuit** separately from **Output**.
2. Close the serial monitor. Click **Flash…**, then **Connect Diretta**.
   Pick **Diretta** or **Diretta Boot**. Weirdo starts the loader if needed.
3. If the browser loses the port during reset, click **Connect Diretta** again
   and choose **Diretta Boot**. Double-tap RESET if it doesn’t appear.
4. Check the program and circuit details before confirming replacement. Both
   stay on the board after power-off. The USB bootloader stays installed.
   Leave the board plugged in until the IDE reports verification.
5. If serial didn’t open automatically, click **Open serial** and choose
   **Diretta**. Send `?` to see
   `Hello from Diretta`.

### Try MicroPython on Diretta

Choose **New Diretta project**, select **MicroPython** and click **Create**,
or run the following command.

```sh
weirdo init blink --board diretta --runtime micropython
```

Edit `src/main.py` and select **Build**. The starter flashes D2 three times.
To import another module, create `helpers.py` beside `main.py` and use
`import helpers`. Keep up to 64 modules directly in `src/`. The browser
embeds their UTF-8 source in the firmware and links the MicroPython VM.
The board compiles the code at startup, so Python syntax and runtime errors
appear on serial. Build verification covers the firmware layout.

This path is experimental. An edited program ran on Diretta after a power cycle and a soft reset.
The REPL and 1200-baud return to the loader worked. To try it, follow the
USB steps above and check both payloads before choosing **Install MicroPython
on Diretta**. Open serial for the Python prompt. Editing a file requires
another build and flash because this runtime has no writable filesystem.
Use the desktop CLI for precompiled bytecode and third-party Python packages.

## Compiler boundaries

[prepare.py](../web/compiler/prepare.py) runs during packaging. It captures
LLD's link inputs from the native tutorial build, removes the sketch object,
checks the remaining entry points and packages the generated linker scripts.
It pins the checksum of the [RISC-V Wasm toolchain](https://github.com/NoNamedCat/riscv-wasm-toolchain/releases/tag/v0.1.0).
The [Rust pack](../web/compiler/rust/pack.py) pins a
[WASI build of rustc 1.83.0-dev](https://github.com/oligamiq/rust_wasm/releases/tag/v0.2.1-release)
and its library sources. It builds matching RISC-V core libraries and
links through a small C ABI to the native HAL and Embassy executor.
The desktop compiler is newer, so some Rust syntax and APIs differ.
Rust builds require shared Wasm memory. Vite sets
`Cross-Origin-Opener-Policy: same-origin` and
`Cross-Origin-Embedder-Policy: require-corp`. Set both headers on your
HTTPS server as well. The tool pack and distribution are ignored by Git. Regenerate after changing
the SDK or CLI. Before distributing a pack, review the compiler, binutils,
headers and runtime licenses and provide corresponding sources and notices.

At build time [the worker](../web/compiler/worker.js) verifies file hashes and
runs GCC C++17, GNU as and ld in fresh Wasm instances. Each receives only its
in-memory inputs. The [Wasm checker](../web/compiler/src/lib.rs) reuses the
CLI's CH32 and AG32 ELF validation and rejects unavailable Logica drivers.
The hashes detect a mismatched download. They do not authenticate a compromised
origin.

Both profiles support up to 64 source files, including nested C++ folders. Logica uses
the CH32X035G8U6 core and IRQ profile with 60 KiB of application flash and
2 KiB reserved for storage. The compiler pack checks the starter files
against `weirdo init --board logica --runtime arduino` at packaging time.
Diretta uses the experimental AG32 Arduino runtime, 36 KiB of application
flash and a fixed FPGA circuit for USB serial and D2 on IO18. The native
packaging step builds that circuit once. Two more tests build Verilog projects
in the browser.

Arduino tabs under `src/` are combined with `main.ino` first, then in filename
order. The IDE adds Arduino.h and simple prototypes. Declare more complex
functions explicitly. Define setup and loop only once across the sketch.

Diretta projects can change the circuit. **FPGA: New Verilog Circuit** or
**FPGA: New VHDL Circuit** in the command palette adds a file in `fabric/` and its entry in `weird.toml`, the same
layout desktop Weirdo builds. A build runs Yosys, then
[`weird-agrv2k`](../crates/weird-agrv2k/) compiled to WebAssembly for placement,
routing and the bitstream. Finished circuits stay in the browser's cache, so
editing only firmware skips those steps. The browser can't build arbitrary Cargo
projects or program Aria.

Rust projects compile the HAL's own drivers with the application; see
[`web/compiler/rust/api.rs`](../web/compiler/rust/api.rs). Only startup, the trap and USB come
from a runtime built in advance, which the generated `board.rs` starts with the
project's clock and circuit. Arduino and MicroPython have no `board.rs`. Their runtime,
[`runtimes/ag32/src/browser.rs`](../runtimes/ag32/src/browser.rs), reads a table that
`crates/weirdo-core/src/browser/circuit.rs` writes as assembly. For MicroPython the
IDE also gets a linker script and symbols, which link only the drivers that the
circuit uses and put each in the flash slot that has room.

**Simulate** runs a `_tb.v`, `_tb.sv` or `_tb.vhd` testbench with Icarus Verilog, in the
browser and the desktop app. The same Icarus checks Verilog files while you
type. `weirdo sim` runs the same `icarus.pack` in `wasmi`, see
`crates/weirdo/src/sim.rs`. Icarus takes files that
[`src/verilog/uses.ts`](src/verilog/uses.ts) finds and the build takes files that
`crates/weird-board-config/src/fabric/sources.rs` finds, by the same rules.
`properties.rs` beside it turns concurrent assertions into plain ones for the
simulator. **Check build** in the waves runs the testbench on the synthesized netlist too.
`crates/weirdo-core/src/fabric/built.rs` plans the steps and compares the outputs, for
[`src/simulation/built.ts`](src/simulation/built.ts) and `weirdo sim --built`.

[`crates/weird-vhdl`](../crates/weird-vhdl/) turns VHDL into SystemVerilog, which Icarus and
Yosys then read like any other file. It translates each entity once for each set of
generics, and separately for the FPGA and for a simulation, because `wait`, `'U'` and
range checks only work in a simulation. `sources.rs` decides what to translate, and
`crates/weirdo-core/src/browser/vhdl.rs` does it for the browser. The testbenches in
`crates/weird-vhdl/tests/ghdl` have what GHDL 6.1 printed for them, and a test in
`crates/weirdo/src/sim.rs` compares.

A `_tb.py` testbench runs on cocotb. [`toolchains/icarus/cocotb.cpp`](../toolchains/icarus/cocotb.cpp)
builds cocotb's own interface to Icarus into `vvp.wasm`, and
[`toolchains/cocotb/simulator.py`](../toolchains/cocotb/simulator.py) takes the place of its
compiled Python module. The browser and the desktop app run Python as WebAssembly, with
Pyodide, in the worker of the simulator, see
[`src/simulation/python.ts`](src/simulation/python.ts). `weirdo sim` runs the user's Python
and answers it over pipes, see `crates/weirdo/src/sim/python.rs`.
`test/python.test.mjs` compares the two. [`toolchains/cocotb/build.sh`](../toolchains/cocotb/build.sh)
collects cocotb and pytest in `cocotb.pack`, which is committed.

**Circuit** shows the result of `weirdo circuit`: pins, space, the slowest
path and the netlist, which [`src/circuit/`](src/circuit/) draws with elkjs. Its
Rust side is `crates/weirdo-core/src/fabric/report.rs`. **Chip** draws `layout.json`,
which `crates/weird-agrv2k/src/layout.rs` writes for each build and
`crates/weirdo-core/src/fabric/chip.rs` puts in the project's terms. **Capture** in the same
tab records the signals in `[fabric.capture]` on Diretta. The recorder is
`crates/weird-board-config/fabric/capture.v`. The firmware's USB driver answers
[`src/capture/`](src/capture/) between the program's own output, see
`crates/weird-hal-agm/src/capture.rs`. **Controls** sets the signals in `controls` over
the same link. `crates/weird-board-config/src/fabric/control.rs` adds them to the
project's Verilog, and `crates/weirdo-core/src/fabric/written.rs` takes them out of the
schematic. [`src/moment/`](src/moment/) holds the time
and signal that the waves, the code and the schematic share.
[`src/simulation/decode.ts`](src/simulation/decode.ts) reads UART, SPI and I2C in the
waves of a simulation or a capture.
`src/circuit/evaluate.ts` computes every wire of the netlist from the recorded signals, and
`src/circuit/why.ts` follows a value back to its causes. `test/moment.test.mjs`
checks both against Icarus.
`src/circuit/machines.ts` finds state machines by trying every state of a register, for
**States** and for the names in the waves.

**Prove** checks assertions with the SAT solver in Yosys.
`crates/weirdo-core/src/fabric/prove.rs` plans the scripts for the browser and
`weirdo prove`. `rules.rs` beside it turns the rules in `[fabric.timing]` into
assertions. [`src/prove/`](src/prove/) runs the scripts in a worker. The desktop
app runs `weirdo prove --json`.

On CH32X035 boards, **Capture** in the activity bar records pins instead. `capture = true`
in `weird.toml` links `crates/weird-hal-wch/src/capture.rs` into the program, and
[`src/capture/pins.ts`](src/capture/pins.ts) talks to it. `test/pins.mjs` emulates it.

**Debug** builds a program with the debugger of `crates/weird-link/src/debug.rs` in it,
which stops and steps the program with the processor's own triggers. `debug.rs` in
`crates/weird-hal-wch` and `crates/weird-hal-agm` connects it to each chip. It answers over the program's serial port, like the
recorder. [`crates/weirdo-debug`](../crates/weirdo-debug/) reads the ELF's debug
information as WebAssembly: lines, variables, the stack and how to step.
[`src/debug/`](src/debug/) connects the two. `test/processor.mjs` emulates the board
for the tests.

The Verilog outline, definitions and suggestions come from a small parser in
[`src/verilog/parse.ts`](src/verilog/parse.ts), and for VHDL in
[`src/verilog/vhdl.ts`](src/verilog/vhdl.ts). [`toolchains/icarus/build.sh`](../toolchains/icarus/build.sh)
compiles Icarus to `icarus.pack`, which is committed because it needs Zig, Bison,
Flex and gperf. Run the script and commit the result after changing it.
See the
[browser CLI validation record](../docs/internal/development/validation/browser-cli.md).

## Configure GitHub on Cloudflare

The [GitHub App](https://github.com/apps/weirdware-ide) is registered
under `weirdparts`. It uses the OAuth web flow. Check these [registration settings](https://docs.github.com/en/apps/creating-github-apps/registering-a-github-app/registering-a-github-app).

| Field | Value |
| --- | --- |
| Homepage URL | `https://app.weirdware.net` |
| Callback URL | `https://app.weirdware.net/api/auth/callback/github` |
| Expire user authorization tokens | On |
| Request user authorization during installation | Off |
| Enable Device Flow | Off |
| Setup URL | Leave empty |
| Redirect on update | Off |
| Webhook Active | Off |
| Where can this GitHub App be installed? | Any account |
| Account permissions | Email addresses read-only |
| Repository permissions | Contents read and write, Metadata read-only |
| Required for Create private repository | Repository creation write for [creating private repositories](https://docs.github.com/en/rest/repos/repos#create-a-repository-for-the-authenticated-user) |
| All other permissions, including Administration | No access |

[Install the app](https://github.com/apps/weirdware-ide/installations/new) on a single test repository first. GitHub uses the callback above to return to the draft that initiated sign-in.

### Create a private repository from a draft

In **Source Control**, expand **Create private repository**. Check the
account above the name field. The IDE creates repositories under the signed-in
personal account. Installing the app on an organization only covers that
organization.

If prompted, install the GitHub App on your personal account or review
[pending permissions in GitHub](https://github.com/settings/installations).
Approve **Repository creation** and return to the draft. Select **Check
access again**. GitHub [grants the app access to repositories it creates](https://docs.github.com/en/apps/creating-github-apps/registering-a-github-app/choosing-permissions-for-a-github-app),
so you can keep access to your other repositories limited.

If GitHub created the repository but the connection failed, select **Retry
connection** in the same panel. It reads the new repository without creating
another one. Review and stage your files before committing.

### Configure the Worker

Run these commands from `app/`. Use `pnpm db:local` for a local D1 database.
The production `DB` binding points at the existing `weirdware-ide` database in
the Weirdware account. Use `pnpm exec wrangler d1 migrations list DB --remote`
to check for pending migrations and `pnpm db:remote` to apply them. To change the
schema, edit `worker/schema.ts`, run `pnpm db:generate` and review the SQL
in `migrations/` before applying it.

The production Worker already has its three secrets. Use the following
commands only for initial setup or a planned rotation. Routine deployments
use `pnpm exec wrangler deploy --strict` and keep the existing values.

```sh
pnpm exec wrangler secret put GITHUB_CLIENT_ID
pnpm exec wrangler secret put GITHUB_CLIENT_SECRET
pnpm exec wrangler secret put BETTER_AUTH_SECRET
```

Use the GitHub App's client ID and client secret. Generate a separate random
Better Auth secret with at least 32 bytes of entropy and keep it stable across
deployments. Better Auth uses it to protect the stored provider credentials.
Keep secrets out of Vite, Git and request logs. Vite alone serves the offline
IDE. The account and assistant features run on the Worker.

### Accounts and the API

Open **Source Control** and sign in. The GitHub App installation controls
which repositories the IDE can access. Better Auth stores sessions and encrypted
GitHub access and refresh tokens in D1. The browser gets an HttpOnly session
cookie. Sessions last 30 days and renew on use after a day. **Sign out** ends
one session. **Disconnect everywhere** ends all sessions and clears stored tokens
even if GitHub cannot confirm remote revocation.

Choose **Color mode** on the welcome page or in **Settings**. **System** is
the default and follows your device as it changes. **Light** and **Dark** stay
fixed. **Save to account** and **Load from account** share the selected mode,
font size and build shortcut across devices. Disconnecting keeps these settings. Drafts
and staged edits stay in the browser. You can build without an account.

Hono serves the signed-in API under `/api/v1`. Open `/api/docs` on the Worker
for Scalar or fetch the generated OpenAPI description at `/api/openapi.json`.
Only the GitHub sign-in, callback and sign-out routes are exposed under
`/api/auth`. The assistant uses its own short-lived Durable Object.

Test by opening a project, creating a branch,
staging one edit, then editing again. **Commit & push staged** should send
only the staged version. A moved branch requires a pull and review.

Leave callback wildcard matching off. The local test below simulates GitHub
and requires no additional callback or real credentials.

## Connect an MCP client

Open **Assistant (MCP)** in the activity bar. Select the permissions you
want to grant for this tab and choose **Pair assistant**. Use **Copy bearer
token** to supply the token privately to a trusted Streamable HTTP client.
Set its endpoint to the IDE origin followed by `/mcp`. The token grants
access for up to an hour. **Revoke access**, a closed tab or a workspace
change ends the session. Reconnect after a Worker restart.

The assistant can list and read source files, build and read diagnostics
according to the selected permissions. Requests to replace a file or read
recent serial output need approval each time. A program request can only
open the local upload review. Only you can choose the device, confirm a
write, save to disk or publish a GitHub commit. The relay forwards authorized
data to the client, including potentially sensitive source and serial text.
Check the project before granting read access. Excluding common credential
filenames cannot detect embedded secrets.

## Check the Worker and deployment

Merging to `main` triggers the [production workflow](../.github/workflows/deploy.yml)
for both websites. It builds the browser compiler from source and caches it
by its inputs. The deploy job uses the tested static assets, applies D1
migrations, publishes both Workers and checks the live sites. See the
[deployment guide](../docs/README.md#deploy-to-docsweirdwarenet) for retries
and credential setup.

Use `pnpm test:worker --api-only` to test sign-in, D1 storage and GitHub writes
without building the IDE or downloading compilers. After `pnpm build`, run `pnpm check:worker`, `pnpm test:worker` and
`pnpm exec wrangler deploy --dry-run`. The local test uses dummy credentials
and Chrome on loopback port 8816. It checks the OAuth redirect, state
rejection, token rotation, session revocation, saved settings, staged commits, branch conflicts,
MCP permissions, editing, browser builds and revocation without
contacting a repository. It does not exercise a live token exchange.

The Worker serves the IDE and both services on `app.weirdware.net`. Assets
larger than 12 MiB are split into hash-checked chunks for Cloudflare.
The build serves the client dependency licenses at `/client-licenses.txt` and
the tool notices and upstream source downloads at `/licenses.txt`. Update
`notices/` when changing any tool or runtime. Verify the source versions,
license terms and archive links before each release. Enable
`PUBLIC_WEIRDWARE_IDE=true` in the documentation build only after the
production starter links work. Opening a starter creates a fresh draft.
