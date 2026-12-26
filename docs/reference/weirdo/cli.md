# Command reference

`weirdo` builds, loads and monitors firmware for the supported boards, and
manages the project's tools and libraries. Run `weirdo COMMAND --help` for
the flags in your installed version. See [boards](https://docs.weirdware.net/) for target-specific setup.

```text
weirdo [--env ENV] [--board BOARD] [--port PORT] [--device UID] COMMAND
```

## Global options

Pass these four options before or after any command.

| Option | Effect |
| --- | --- |
| `--env ENVIRONMENT` | Select a named environment in `weird.toml`. Defaults to `default_env` |
| `--board BOARD` | Use this catalog board id or board file instead of the environment's board. Environment overrides still apply |
| `--port PORT` | Use this serial port instead of the project's `[env.NAME.upload]` selection or automatic matching |
| `--device UID` | CH32 only: select a native USB ISP device by chip UID when several are connected |

Not every command uses every option. Commands refuse options they would ignore:

| Command | Refuses |
| --- | --- |
| `init` | `--env`, `--port` |
| `add`, `remove`, `lock`, `sync`, `tree` | `--board`, `--port` |
| `cache prune`, `pioc` | `--env`, `--board`, `--port` |
| Any D121 command | `--device` |

## Command overview

| Task | Commands |
| --- | --- |
| Create and inspect projects | [`init`](#init), [`board`](#board) |
| Libraries and tools | [`add`](#add), [`remove`](#remove), [`lock`](#lock), [`sync`](#sync), [`tree`](#tree), [`cache prune`](#cache-prune) |
| Build | [`build`](#build) |
| Load firmware | [`run`](#run), [`flash`](#flash), [`dump`](#dump), [`info`](#info) |
| Terminal and devices | [`monitor`](#monitor), [`ports`](#ports) |
| MicroPython on the device | [`deploy`](#deploy), [`fs`](#fs) |
| CH32X035 | [`option-bytes`](#option-bytes), [`erase`](#erase), [`pioc`](#pioc) |

Which loader commands work depends on the chip:

| Command | D121 | CH32X035 | AG32 |
| --- | --- | --- | --- |
| `run` | Loads SRAM over the ROM UART | Unavailable. USB ISP has no RAM execution | Regular Rust projects on Diretta load RAM over USB-C. Custom AG32 uses SWD |
| `flash` | Programs SPI NOR through an SRAM agent | Programs internal flash over USB ISP. Checked ELF images only | Diretta saves the built program and circuit over USB-C. Custom AG32 uses SWD |
| `flash --bin`, `dump` | Full-device dump and restore | Unavailable. USB ISP cannot read code flash back | Unavailable |
| `info`, `info flash` | ROM loader and NOR identity | ROM chip query and flash partition layout | DAP identity or Diretta USB handshake. `info flash` unavailable |
| `option-bytes`, `erase` | Unavailable | Available | Diretta erases the saved project over USB. Option bytes unavailable |
| `deploy`, `fs` | MicroPython projects | Unavailable. CH32X035 has no MicroPython | Unavailable |
| `monitor` | UART console | USB CDC console | UART0 console through a `uart0` fabric core and a USB serial adapter |

## Project selection

Weirdo reads the nearest `weird.toml` in the working directory or its parents.
This excerpt uses the local board file of a custom D121 project.

```toml
schema = 1
default_env = "prototype"

[env.prototype]
board = "boards/custom.toml"
boot = "d121-rom-sram"
manifest_path = "Cargo.toml"
bin = "app"

[env.prototype.upload]
# Optional when several adapters are connected:
# port = "/dev/cu.usbserial-110"
# serial = "adapter-serial-number"
```

Run commands inside the project to pick up its configuration.
See [custom boards](../../src/content/docs/hal/board-files.md#project-environments) for
environment inheritance and overrides.

### Port selection

The board profile supplies the chip, transport backend, USB hints and reset
instructions. A USB ID such as `1a86:7523` identifies a common WCH serial
bridge, not a particular board. Automatic selection therefore needs a board
profile and exactly one matching device. A configured `serial` narrows the
match. `--port` or `port` selects an explicit path. Weirdo never sends probe
commands to every serial port, and `weirdo ports` only lists them.

On CH32 boards, `--port` selects the running application's CDC port and
`--device` selects a chip already in the ROM loader. An ambiguous selection
fails.
A USB serial number is not a chip UID, and an ISP VID/PID alone does not
identify a chip model or board pinout.

## Create and inspect projects

### init

Create an application. Without flags, `init` asks for the board, chip and
runtime in a terminal menu.

```text
weirdo init [--board BOARD | --custom [--chip CHIP] [--from BOARD]] [--runtime RUNTIME] PATH
```

| Flag | Effect |
| --- | --- |
| `--board BOARD` (global) | Start from a catalog board or a local board file |
| `--custom` | Scaffold a custom board in `boards/custom.toml` |
| `--chip CHIP` | Custom chip ID. Choose `ch32x035g8u6`, `ch32x035c8t6`, `ag32vf303kcu6`, `d121bav` or `d121bbv` |
| `--from BOARD` | With `--custom`: copy a catalog board or local board file as the starting point. `--chip`, if given, must match |
| `--runtime RUNTIME` | `embassy`, `rust`, `arduino` or `micropython`. Diretta defaults to `rust`. MicroPython runs on Diretta and custom D121 boards |

```sh
weirdo init chiare --board chiare --runtime rust
weirdo init diretta-app --board diretta
weirdo init revision-b --custom --from diretta --runtime rust
weirdo init panel --custom --chip d121bav --runtime embassy
```

`--board` conflicts with `--custom`, `--chip` and `--from`. Without a terminal,
`init` fails on a missing required choice and never prompts for an optional
flag. The destination must not exist, and its parent must. Rust templates vendor the
bundled SDK into `vendor/weird-hal` with relative paths. Arduino and
MicroPython templates use the SDK of the installed weirdo and pin their tools
in `weird.toml`.

### bootloader

`weirdo --board diretta bootloader` builds the SDK's own loader and USB
circuit without opening hardware. Add `--install` for the one-time SWD
write. This replaces existing firmware. SWD remains the independent
recovery path. See [USB uploads](https://docs.weirdware.net/hal/diretta-usb/).

Diretta ships with this loader. From a new project, `run`, `flash`,
`erase --yes` and `info` all use USB. New Diretta projects include the
`usb0` core. After `board::init()`, the USB0 interrupt handles requests
in the background. Weirdo opens `Diretta` at 1200 baud and drops DTR
to start the loader. Close any serial monitor first.
Press RESET once to return to the saved program after `info`. Use
`--port PATH` to choose between multiple boards.
There is no automatic SWD fallback. Outside a project,
use `weirdo --board diretta info` to check the connection or
`weirdo --board diretta erase --yes` to clear the saved project.

### board

These commands inspect configuration without connecting to hardware.
`board list` shows built-in definitions. The [Chiare preset](https://docs.weirdware.net/boards/chiare/) creates a local
snapshot in `boards/chiare.toml`. Use `weirdo --board chiare monitor` to
open the console from outside a project. [Aria](https://docs.weirdware.net/boards/aria/) has no chip target.
The [Diretta guide](../boards/diretta.md) covers SWD flash and UART0 as well.

| Command | Effect |
| --- | --- |
| `board list` | List the catalog boards |
| `board check BOARD` | Validate a catalog id or local board file. Checks logical pin routes, not package bonding or PCB wiring |
| `board config` | Print the selected environment after inheritance and overrides, as TOML |
| `board linker [OUTPUT]` | Export the generated linker script, to OUTPUT or standard output. CH32 exports the `memory.x` used by the upstream runtime. Refuses Arduino and MicroPython projects. Never overwrites an existing OUTPUT |

```sh
weirdo board check boards/custom.toml
weirdo --env prototype board config
weirdo board linker memory.x
```

## Libraries and tools

Rust libraries live in `Cargo.toml`, with resolved versions in `Cargo.lock`.
Weirdo runs Cargo to edit and resolve them, so direct Cargo commands and
rust-analyzer see the same files. Arduino and MicroPython libraries live in
`[env.NAME.libraries]` in `weird.toml`, with resolved versions in `weird.lock`.
See [Arduino libraries](../arduino/libraries.md) and
[MicroPython libraries](../micropython/libraries.md).

All five library commands accept these flags:

| Flag | Effect |
| --- | --- |
| `--locked` | Fail if declarations and the dependency lock disagree. Conflicts with `lock --upgrade` |
| `--offline` | Use only locally cached tools and sources, without network access |

`add`, `remove`, `lock` and `tree` also accept `-p, --package MEMBER` to choose
a member of a Cargo workspace. A member manifest selects that member. A virtual
workspace with several members needs `--package`. Dependency edits change only
the selected member, while `Cargo.lock`, fetch and update cover its workspace.
Environments pointing at the same package share its declarations. Each command
prints the affected manifest and lockfile.

`--env` selects the application's `manifest_path`. You can manage dependencies
before the board's wiring, clocks and memory pass validation. Editing commands
need an application manifest and never edit bundled examples. Weirdo passes
Cargo errors through. If Cargo changes a manifest or lockfile before failing,
weirdo names the changed files so you can review them.

### add

Add libraries to the selected runtime's manifest and refresh its lock.

```text
weirdo add [OPTIONS] [NAME[@VERSION]]...
```

| Flag | Runtime | Effect |
| --- | --- | --- |
| `--path PATH` | All | Local library, relative to the shell's current directory |
| `--url URL` | Arduino, MicroPython | MicroPython package metadata or `.py` source, or an Arduino ZIP or GitHub repository |
| `--git URL` | Rust | Git repository |
| `--branch`, `--tag`, `--rev` | Rust | Git reference. Each needs `--git` |
| `--registry NAME` | Rust | Alternative Cargo registry |
| `--rename NAME` | Rust | Dependency name in your code |
| `-F, --features LIST` | Rust | Enable features of the dependency |
| `--no-default-features`, `--default-features` | Rust | Control the dependency's default features |
| `--optional`, `--no-optional` | Rust | Mark the dependency optional or not |
| `--dev`, `--build` | Rust | Add to `[dev-dependencies]` or `[build-dependencies]` |
| `--target TARGET` | Rust | Target triple or `cfg` expression for the declaration |

```sh
weirdo add embedded-graphics@0.8 --no-default-features
weirdo add --path ../sensor-driver --optional --features async
weirdo add --git https://example.com/driver.git --rev COMMIT --rename sensor
weirdo add serde@1 --no-default-features --features derive
```

Cargo writes a `--path` dependency relative to the edited manifest. The version
and features you choose must still support the embedded target.

### remove

Remove libraries by their declared names and refresh the lock. Accepts
`--dev`, `--build` and `--target` for Rust sections.

```sh
weirdo remove embedded-graphics
```

Cargo handles inherited workspace dependencies, including removing unused
workspace declarations.

### lock

Resolve dependencies into `Cargo.lock` or `weird.lock`.

```text
weirdo lock [--upgrade [NAME]... [--precise VERSION]]
```

| Flag | Effect |
| --- | --- |
| (none) | Resolve manual edits while keeping existing versions wherever possible. For Rust this is Cargo's conservative workspace update |
| `--upgrade` | Request newer versions for every dependency, or only for the named packages and whatever Cargo must change with them, within the manifest requirements |
| `--precise VERSION` | With `--upgrade` and exactly one name, pin that dependency to a version or Git revision |

```sh
weirdo lock
weirdo lock --upgrade
weirdo lock --upgrade embedded-graphics
weirdo lock --upgrade embedded-graphics --precise VERSION_OR_REVISION
```

### sync

Install the project's pinned [toolchain](toolchains.md) into the shared
store (`~/.weirdo/`, or `WEIRDO_HOME`) and fetch dependencies for the firmware
target, including build dependencies. For CH32 projects it also installs the
`riscv32imc` target and builds the USB ISP helper. For Arduino and MicroPython
projects it prepares the environment's libraries under `.weirdo/libraries/`.
`sync` can create or refresh `Cargo.lock`. Add `--locked` to require it
unchanged. `sync` never connects to hardware.

```sh
weirdo sync
weirdo sync --locked --offline
```

### tree

Show the selected application's locked dependency graph. `tree` always runs
with `--locked`, so run `weirdo lock` first if the lockfile is missing or stale.

| Flag | Effect |
| --- | --- |
| `-F, --features LIST` | Add application features on top of the environment's |
| `-i, --invert PACKAGE` | Explain why a package is present |
| `-e, --edges KINDS` | Edge kinds, default `normal,build`. Use `features` to show feature activation or `all` to include development dependencies |
| `--depth N` | Limit the depth |
| `--prefix STYLE` | `indent` (default), `depth` or `none` |

```sh
weirdo tree --invert embedded-graphics
weirdo tree --edges features
```

For Rust, `tree` uses the firmware target, disables default application
features and adds the board's chip and environment features, matching
`weirdo build`. It composes the board definition without validating wiring.
Without a selected board, it shows only the features you selected explicitly,
and says so.

### cache prune

Remove toolchains, packages and downloads that no registered project uses.
See [managed toolchains](toolchains.md#free-space).

```sh
weirdo cache prune
```

## Build

### build

Build firmware for the selected board without connecting to hardware. The
build prints the full image path. Each environment builds into
`target/weirdo/ENV/`.

```text
weirdo build [EXAMPLE]
weirdo build --list
```

| Argument or flag | Effect |
| --- | --- |
| `EXAMPLE` | Build a bundled example instead of the environment's application |
| `--list` | List bundled examples (`console`, `interactive`) |

```sh
weirdo build
weirdo --env prototype build
```

`build` and `run` install missing tools automatically. `run` and `flash`
validate and prepare their inputs themselves, so there is no separate
packaging step. The D121 backend accepts SRAM ELF or AIC images for Rust and
checked `.wapp` PSRAM applications for Arduino and MicroPython. It rejects
signed images, unsupported memory layouts, and missing or mismatched board
configuration.

## Load firmware

> [!NOTE]
> On custom D121 boards, close other monitors, remove any recovery SD card
> and [enter ROM download mode](../chips/d121/flash-and-recovery.md#before-you-start)
> before each operation that starts a new loader session.

### run

D121 and AG32. Build the application unless you pass an image. On D121, load it
into SRAM, read back every block to verify it, start it and open the terminal on
the same connection. `run` does not change flash.

On Diretta, `weirdo run` builds regular Rust projects for RAM and exits
after USB verification. Embassy, Arduino and MicroPython require `weirdo flash`.
The USB loader disconnects before your program starts. New projects
reconnect as `Diretta` automatically. If weirdo can't find the board,
see [USB recovery](https://docs.weirdware.net/hal/diretta-usb/#if-weirdo-cant-find-the-board).
Run `weirdo monitor` to use the application USB port.

On a custom AG32 board with `ag32-dap-sram`, validate the ELF, flatten its load segments, reset and halt the chip
through the AG32-aware OpenOCD, run one SRAM session, and
require the execution mailbox to report the AG32 signature, device ID and an
SRAM PC. A failed session is not retried. The console is UART0, which reaches
pins only through a `uart0` fabric core: with one, `--port` names the serial
adapter and `run` opens the console before the program starts; without one, pass
`--no-monitor`. `--initiate` is refused. An environment with
`boot = "ag32-flash"` is written with `weirdo flash` instead.

```text
weirdo run [IMAGE | --example EXAMPLE] [--initiate] [--no-monitor] [MONITOR FLAGS]
```

| Flag | Effect |
| --- | --- |
| `IMAGE` | Load an existing ELF, AIC or `.wapp` without building. AG32 accepts checked ELF only |
| `--example EXAMPLE` | Build and load a bundled example |
| `--initiate` | D121: send the host handshake as well as waiting for ROM beacons. Accepts either the ACK or the beacons. AG32: refused |
| `--no-monitor` | Close the connection after starting the firmware. SWD on AG32 requires this without `uart0`. Diretta USB already skips the terminal |
| `--elf`, `--seconds`, `--log`, `--no-input` | Monitor options. AG32 refuses them with `--no-monitor` |

```sh
weirdo run
weirdo run --example console --initiate
weirdo run path/to/application.aic --initiate
weirdo --board diretta run
```

For Rust, `run` packs the ELF into the vendor AIC format and uploads it. For
Arduino and MicroPython, it uploads an SRAM first stage that then receives,
verifies and starts the PSRAM application. The loader requires ROM stage 0
before it writes memory. It restricts uploads to the SRAM image window and
executes nothing until a readback succeeds. If the application console is not
UART0, use `--no-monitor` and open `monitor` on the console's own adapter.
After a failed handoff, repeat BOOT/RESET.

### flash

In a Diretta project, `weirdo flash` selects the USB flash layout and
builds the selected runtime, program and circuit. The saved application starts
after verification. To deliberately bypass the loader over SWD, see
[direct flash and recovery](../boards/diretta.md#flash-boot).

Program and verify firmware in persistent storage. Without an image, `flash`
builds the selected environment first.

```text
weirdo flash [IMAGE] [--initiate] [--attach] [--baud BAUD]
weirdo flash --bin DUMP [--initiate] [--attach] [--baud BAUD]
```

| Flag | Effect |
| --- | --- |
| `IMAGE` | Firmware image. Omit it to build first |
| `--bin` | D121: write a full-device dump made by `weirdo dump`. Needs its companion `.toml` manifest |
| `--initiate` | D121: send the ROM handshake. CH32: ask the running application to enter USB ISP first |
| `--attach` | D121: reuse a flash agent already running in SRAM |
| `--baud BAUD` | D121: agent transfer rate, 115200, 460800 (default) or 921600 |

For a D121 project with a persistent environment named `flash`, choose
one of these operations. The last command restores a full-device backup.

```sh
weirdo --env flash flash --initiate
weirdo --env flash flash target/weirdo/flash/application.wapp
weirdo flash --bin factory.bin
```

On the D121, `flash` requires an environment with `boot = "d121-spi-nor"` and
the board's recovery hook. It uploads a temporary SRAM agent, then programs and
verifies only the sectors the image covers. It does not back up the device
first. For Arduino and MicroPython, `flash` writes both the PSRAM application
partition and the first-stage loader. It leaves the filesystem partition and
the secondary ROM slot intact. When it reports `Flash verified`, tap RESET without BOOT. See
[flash and recovery](../chips/d121/flash-and-recovery.md).

On CH32, `flash` accepts only checked ELF images. If the board uses the
`usb-cdc-1200` reset and no ROM loader is present, `flash` finds the running
application and requests USB ISP itself. Otherwise it waits up to 60 seconds for the ROM loader, so start the command before you plug in a blank
board or hold BOOT. Passing `--port` implies `--initiate`. The ISP helper reads
the chip ID from the ROM and refuses a part other than the board definition's
`chip`. If the board declares `[option_bytes]`, `flash` also refuses a device
whose PA21 function differs.

### dump

D121 only. Save the complete flash contents to a new file and verify them with
a second full read. If the reads match, `dump` also writes `OUTPUT.toml`, the
manifest that `flash --bin` requires. `dump` refuses existing files.

```text
weirdo dump OUTPUT [--initiate] [--attach] [--baud BAUD]
```

```sh
weirdo dump factory.bin
weirdo --env flash flash app.aic --attach --baud 460800
```

The flash agent stays in SRAM afterwards, so a following command can use
`--attach`.

### info

Query the device's loader.

For Aria, run `weirdo --board aria info` without a project. Hold the left
BOOT button while connecting USB, then release it. This experimental check
waits up to 60 seconds for a single WCH loader and requests only its chip
model. A CH572 reply cannot distinguish packages or board revisions.
Aria has no upload command or automatic reset support.

| Command | D121 | CH32 |
| --- | --- | --- |
| `info [--initiate]` | Report the ROM boot stage and the selected board profile | Query the chip over USB ISP |
| `info flash [--initiate] [--attach] [--baud BAUD] [--set-baud BAUD]` | Upload the flash agent and report NOR identity and capacity without programming | Print the application and data partitions and what `flash` preserves |

`--set-baud` changes a running agent's UART rate after connecting. It takes
115200, 460800 or 921600. `--attach` and `--set-baud` are D121 only.

```sh
weirdo info --initiate
weirdo info flash --baud 115200
weirdo info flash --attach --baud 115200 --set-baud 460800
```

On the D121, `info` does not prove the chip package marking. Another loader
session may need a fresh manual reset first.

## Terminal and devices

### monitor

Attach a serial terminal to firmware that is already running. `monitor` sends
no loader commands and installs no tools.

| Flag | Effect |
| --- | --- |
| `--baud BAUD` | Override the board's console baud |
| `--elf ELF` | Decode labelled panic and trap addresses against this exact ELF |
| `--seconds N` | Stop after N seconds. Without it, run until Ctrl-] |
| `--log FILE` | Write raw received bytes to a new file. Refuses an existing file |
| `--no-input` | Receive only, even in an interactive terminal |

```sh
weirdo monitor
weirdo monitor --seconds 30 --log /tmp/board-session.log
weirdo --port /dev/cu.usbserial-110 monitor
```

In an interactive terminal, Ctrl-] exits and Ctrl-C goes to the device.
Without a terminal, or with `--no-input`, the session is receive-only and
Ctrl-C exits. Logs contain only received bytes, without host status messages.

`monitor` preserves DTR and RTS and disables the OS hang-up-on-close on macOS
and Linux. Some USB serial circuits reset the target when the host
deasserts DTR. Check the adapter and reset wiring if reopening the port
restarts your application.

#### Source locations

```sh
weirdo --port PORT monitor --elf target/weirdo/prototype/application.elf
```

Use the exact ELF that produced the running firmware. Weirdo uses Rust
`addr2line` and DWARF to decode labelled `pc=`, `mepc=` and `ra=` addresses in
panic or trap lines. It prints function names, inlined frames and source
locations when debug information exists. Weirdo reports addresses outside the
ELF's executable sections as unmatched. A stripped ELF may give only function
symbols. Decoding does not modify the raw `--log` file. Weirdo decodes only the
addresses the firmware reports. It does not reconstruct a stack trace from
arbitrary UART data.

`run` uses a Rust ELF automatically. For Arduino and MicroPython `.wapp`
images, pass the companion `application.elf` explicitly. New builds keep line
information in the ELF without adding it to the uploaded image. Source paths
may use reproducible prefixes such as `/weird-sdk` or `/weirdo-build`. Arduino
sketch diagnostics resolve to the original project files, including
`main.ino`. Keep the matching ELF and sources when you investigate a trap.

#### Cargo runner

New Rust projects include a Cargo runner, so `cargo run --release` builds the
ELF and passes it to weirdo. On D121 projects the runner calls `run`. On CH32
projects it calls `flash`. For an existing D121 SRAM project, add:

```toml
# .cargo/config.toml
[build]
target = "riscv32imac-unknown-none-elf"

[target.riscv32imac-unknown-none-elf]
runner = ["weirdo", "--env", "YOUR_ENV", "--port", "PORT", "run"]
```

The board still needs its BOOT/RESET sequence. The D121 runner loads RAM only.
To program flash, run `weirdo flash` explicitly. Keep `debug = 1` in
`[profile.release]` for source locations.

### ports

List serial ports and WCH USB ISP devices without opening any of them. Each
serial port shows its USB VID:PID, serial number and product string. Each WCH
ROM loader shows its bus and address. On CH32, use `weirdo info` to read its chip UID.

```sh
weirdo ports
```

## MicroPython on the device

The file and deployment commands below require a writable filesystem on
D121. On Diretta edit `src/main.py` and use `weirdo flash` to save it.
Open the interactive Python prompt with `weirdo monitor`.

### deploy

Install the environment's locked MicroPython packages through the running REPL,
without building or flashing firmware. Close other serial monitors and leave
the board running MicroPython.

| Flag | Effect |
| --- | --- |
| `--offline` | Use only cached locked packages and local sources. Needs no toolchain |
| `--no-restart` | Leave the friendly REPL open instead of restarting `boot.py` and `main.py` |
| `--recover` | Repair an interrupted deployment without installing a new set |

```sh
weirdo --port /dev/cu.usbserial-110 deploy
weirdo --port /dev/cu.usbserial-110 deploy --recover
```

`deploy` needs a current `weird.lock`. It allows at most 4096 package files of
up to 4 MiB each. See
[deploy packages](../micropython/libraries.md#deploy-to-a-running-board) for
filesystem ownership, compatibility checks and recovery.

### fs

Manage application and data files on a running MicroPython board without
rebuilding firmware.

| Command | Effect |
| --- | --- |
| `fs ls [PATH]` | List a directory. Default `/` |
| `fs put LOCAL REMOTE [--force]` | Upload, read back to verify, then rename into place. Refuses an existing destination unless `--force` |
| `fs get REMOTE LOCAL [--force]` | Download a file. Refuses an existing destination unless `--force` |
| `fs rm REMOTE` | Remove one file. Refuses package-owned files |
| `fs mkdir REMOTE` | Create one directory. Its parent must exist |

Every `fs` command accepts `--restart`, which runs `boot.py` and `main.py`
afterwards. Without it, the friendly REPL stays open.

```sh
weirdo --env flash --port PORT fs ls /
weirdo --env flash --port PORT fs put src/main.py /main.py
weirdo --env flash --port PORT fs put src/main.py /main.py --force --restart
weirdo --env flash --port PORT fs get /main.py saved-main.py
weirdo --env flash --port PORT fs mkdir /data
weirdo --env flash --port PORT fs rm /data/old.txt
```

`fs` connects to the running REPL, interrupts the application and releases its
devices with a raw soft reset. It does not enter the ROM loader, rebuild
firmware or format storage. Use absolute device paths. The file size limit is
4 MiB.

`fs put` writes the upload next to its destination, closes it, reads it back
and then renames it into place. An interrupted transfer leaves the old file
intact. Weirdo keeps a leftover `.weirdo-upload-NAME` for inspection through
the REPL, and later uploads refuse to overwrite it. `fs get` downloads to a
temporary host file and renames it only after a complete read.

`fs` refuses writes to package-owned files and reserved `.weirdo` paths. Use
`deploy` for locked library sets. After an interrupted package transaction, run
`weirdo deploy --recover` before other file writes. `fs` preserves unrelated
files and the firmware partitions.

A filesystem `/main.py` overrides the frozen application. Remove it and the
frozen one comes back at the next soft reset. A failed transfer leaves the
application stopped, so read the error before you restart it. Weirdo does not
retry a write after a transport error.

## CH32X035 tools

### option-bytes

Read and decode a CH32X035's option bytes through the ROM loader, or change
PA21's function on the CH32X035C8T6.

| Flag | Effect |
| --- | --- |
| `--reset-pin gpio` or `--reset-pin reset` | Show the RST_MODE change for PA21. Writes nothing without `--write` |
| `--reset-delay 128us`, `1ms` or `12ms` | With `--reset-pin reset`, set the RST filter. Defaults to the current filter, or 128us |
| `--write` | Write the change once and read it back. Needs `--reset-pin` |
| `--initiate` | First request ROM loader entry through the running application's serial port |

```sh
weirdo option-bytes
weirdo --port /dev/cu.usbmodemSERIAL option-bytes --initiate
weirdo option-bytes --reset-pin gpio
weirdo option-bytes --reset-pin gpio --write
weirdo option-bytes --reset-pin reset --write
```

`option-bytes` never changes read and write protection or the IWDG, STOP and
STANDBY bits. `--reset-pin gpio` needs `[option_bytes] reset_pin = "gpio"` in
the board definition. Only the read path has hardware coverage on LQFP48.
See [option bytes](../../src/content/docs/chips/ch32x035/option-bytes.md#restore-the-rst-input) for recovery.

### erase

In a Diretta project, `weirdo erase --yes` clears the saved application and
circuit while keeping USB recovery. Older loaders may reject this command.
`weirdo erase --all --yes` uses SWD and removes the loader too. On a custom
AG32 board, erase uses SWD and clears main flash.

On CH32, erase all code flash, including stored data, as a factory reset. Requires
`--yes`. Without it, the command explains what it would do and opens nothing.

```sh
weirdo erase --yes
weirdo --port /dev/cu.usbmodemSERIAL erase --yes --initiate
```

After an erase, the board stays silent on USB until its next power-up. Then the
ROM loader appears for about 10 seconds. Start `weirdo flash`, then plug the
board in. Run `erase` from your project directory so that Weirdo uses
the correct board definition.

### pioc

Assemble, compile, simulate or disassemble programs for the CH32X035 PIOC
co-processor. Works on files only, with no project or hardware.

| Command | Effect |
| --- | --- |
| `pioc asm SOURCE` | Assemble WASM53B-syntax source, or compile a `.rs` [Rust-subset program](../../src/content/docs/chips/ch32x035/pioc-programs.md) |
| `pioc sim SOURCE` | Run a program with the steps from its `sim:` comments, and exit with an error if one fails. See [Watch it run on your computer](../../src/content/docs/chips/ch32x035/pioc-programs.md#watch-it-run-on-your-computer) |
| `pioc disasm INPUT` | Disassemble a `.BIN` of little-endian program words |

`pioc sim` flags:

| Flag | Description |
| --- | --- |
| `--program NAME` | The program to run, if the file has more than one |
| `--waves` | Write every signal to `target/weirdo/sim/NAME.vcd`, or open them in the browser |

`pioc asm` flags:

| Flag | Effect |
| --- | --- |
| `--format FORMAT` | `c` (default): a C/C++ header with `static const uint16_t NAME[]` and `NAME_LABEL` defines; a `.rs` program's statics become `NAME_VAR_REG` data register indices. `rust`: `pub const NAME: [u16; N]` plus label constants. `list`: a disassembly listing with labels. `bin`: little-endian words, as in WASM53B's `.BIN` |
| `--name NAME` | Array name. Defaults to the file stem in upper case, for example `WS2812` |
| `-o, --output FILE` | Write to FILE instead of standard output |

```sh
weirdo pioc asm crates/weird-pioc-programs/asm/ws2812.asm --format rust -o ws2812.rs
weirdo pioc asm crates/weird-pioc-programs/asm/ws2812.asm --format bin -o ws2812.bin
weirdo pioc disasm ws2812.bin
weirdo pioc sim src/main.rs --program square --waves
weirdo pioc asm square.rs -o square.h
```

## Environment variables

| Variable | Effect |
| --- | --- |
| `WEIRDO_HOME` | Absolute path of the shared tool store. Default `~/.weirdo` |
| `WEIRDO_SDK` | Absolute path of a weird-hal checkout to build bundled presets and agents against, instead of the SDK embedded in the binary. An application's own `manifest_path` still takes precedence for the application build |
| `WEIRDO_ENV` | For direct Cargo builds, the `weird.toml` environment that `weird-board-config` resolves |
| `WEIRDO_CONFIG` | Weirdo sets it for each build to the exact resolved build input. You do not set it yourself |

The installed binary embeds the SDK sources used by bundled examples and the
SRAM agent, and extracts a content-addressed copy into your user cache
directory. Weirdo detects edits to that cached copy and never overwrites them.
Use `WEIRDO_SDK` for an editable checkout.

## Status

Diretta supports automatic reset over USB with a compatible loader and
application. Hardware sessions so far have run on macOS. Linux and
Windows serial behavior is untested on a board.
