# Flash and recovery

This guide assumes a [custom D121 board](../../../src/content/docs/hal/board-files.md#d121-wiring)
with supported SPI NOR, UART0 access and a verified BOOT recovery circuit.
The layout examples use 16 MiB of NOR. Confirm the device, capacity and
partitions on your own board before writing.

- `weirdo dump FILE` saves a verified full-flash backup.
- `weirdo flash` programs the sectors an application image needs.
- `weirdo flash --bin FILE` writes a backup made by `dump` back to the board.
- `weirdo info flash` reads the flash identity and capacity without writing.

None of these commands resets the board for you. Each one uploads a temporary
flash agent into SRAM through the ROM loader. Pass `--attach` to reuse an
agent that is already running instead.

## Before you start

- Close any serial monitor on the board's port.
- Remove any recovery SD card.
- Run these commands inside the project that describes the target.
- Check the board's BOOT and reset circuit. Enter ROM download mode before
  each command unless attaching to a running agent. On designs with an
  active-low BOOT button and a RESET switch, hold BOOT across reset until
  the ROM starts. Confirm the handshake before relying on recovery.

Add `--initiate` to make weirdo start the ROM handshake. Without it, weirdo
waits for the ROM’s beacons. The host cannot operate your reset circuit.

Keep the board connected until the command reports that verification finished.

## Back up the whole flash

```sh
weirdo dump factory.bin --initiate
```

Weirdo reads all 16 MiB into a new file and syncs it to disk. It then reads
the whole device a second time and compares the SHA-256 of both reads. Only
when they match does weirdo write the completion manifest `factory.bin.toml`.
The manifest records the chip, board, JEDEC identity, capacity and digest.
`dump` never overwrites an existing file. A dump without its manifest is
incomplete, and `flash --bin` refuses it.

Keep the binary and its manifest together in durable storage, outside
`target/`.

After a dump, the agent stays in SRAM at the selected baud rate. You can back
up and then program through the same agent:

```sh
weirdo dump before-update.bin --initiate
weirdo --env flash flash app.aic --attach --baud 460800
```

## Flash an application

A persistent build needs an environment with `boot = "d121-spi-nor"`. The board
definition must also declare its BOOT button. For Rust, add this
environment to a scaffold with a working SRAM environment named `prototype`.
For Arduino and MicroPython also define the partitions described below.

```toml
[env.flash]
extends = "prototype"
boot = "d121-spi-nor"
```

To build and flash in one step, leave out the image:

```sh
weirdo --env flash flash --initiate
```

Or build first and flash the image weirdo prints:

**Rust and Embassy**

```sh
weirdo --env flash build
weirdo --env flash flash app.aic --initiate
```

Replace `app.aic` with the path that `build` prints. Rust images are ELF or AIC
files that run from SRAM.

**Arduino and MicroPython**

```sh
weirdo --env flash build
weirdo --env flash flash target/weirdo/flash/application.wapp --initiate
```

Arduino and MicroPython use a checked `.wapp` PSRAM application and an SRAM
first-stage loader. Weirdo builds the matching loader. It programs the
application partition first and the loader last. See [Arduino](../../arduino.md) and
[MicroPython](../../micropython.md) for their persistent projects and the REPL.

When programming succeeds, weirdo prints
`Flash verified. Tap RESET without BOOT to boot it.` Tap RESET to start the new
firmware.

Before it opens the port, `flash` checks the image's board and configuration
identity, its layout and its integrity. It also requires the BOOT recovery
marker that persistent builds carry. If an image lacks the marker, as older
images do, `flash` refuses it before touching the board.

### What gets written

No boot path executes application code directly from flash. Rust images run
from a copy in SRAM. Arduino and MicroPython applications run from a copy in
PSRAM.

`flash` programs and verifies only the sectors the image covers. In a sector
the image only partly covers, it keeps the bytes outside the image. It skips
unchanged sectors. It does not save a backup and does not scan the rest of the
device. Run `dump` first if you want a backup.

The D121 ROM reserves two 128 KiB boot slots, at offset 0 and at `0x20000`.
`flash` writes the Rust image, or the Arduino and MicroPython loader, to the
primary slot. Arduino and MicroPython applications also update their
application partition. Partial sectors use read, modify and write, so
neighboring bytes stay intact. `flash` programs the header sector last. It
leaves the secondary boot slot and all other partitions untouched. The ROM
format makes the secondary slot optional. Inspect its contents before you
count on a fallback there.

The flash agent verifies each page write and each 4 KiB erase, and the host
reads back every changed sector. The agent splits writes at 256-byte page
boundaries. The driver checks the write-enable, busy and protection status
bits and uses bounded waits. It never writes the status registers, programs
OTP or issues a chip erase.

### Arduino and MicroPython layout

The bundled Arduino and MicroPython examples use this layout:

| Region | Offset | Size |
| --- | --- | --- |
| Boot slot 0 (first-stage loader) | `0x0` | 128 KiB |
| Boot slot 1 (left untouched) | `0x20000` | 128 KiB |
| Application | `0x40000` | `0x200000` (2 MiB) |
| Filesystem | `0x240000` | `0xdc0000` (13.75 MiB) |

Firmware updates keep the filesystem. A full-device `flash --bin` replaces it
too. The first stage runs from SRAM and checks BOOT before PSRAM training or
runtime startup. It then loads the application from flash into PSRAM and
verifies it. If the application is missing or corrupt, the first stage
returns the board to the ROM loader.

## Restore a backup

```sh
weirdo flash --bin factory.bin --initiate
```

`--bin` selects a complete dump made by `weirdo dump`. It does not accept an
arbitrary raw binary or any file that happens to end in `.bin`. Before it
opens the port, weirdo checks the manifest, chip, file length and SHA-256. It
then programs and verifies the saved contents.

> [!CAUTION]
> `flash --bin` replaces the entire flash, including any filesystem, and does
> not back up the current contents first. A backup does not identify a unique
> board. When several identical adapters are attached, check that `--port`
> selects the board you mean.

## Reuse a running agent

`--attach` talks to a flash agent that is already in SRAM instead of loading a
new one. Use it after `dump`, after `flash`, or with the SD recovery agent.

`--baud` selects the agent's transfer rate: 115200, 460800 or 921600. The
default is 460800. The ROM upload itself always runs at 115200. After the
upload, the host and agent switch to the selected rate. If the host does not
confirm the change, the agent falls back to 115200 after two seconds. To
change the rate of an agent that is already running:

```sh
weirdo info flash --attach --baud 115200 --set-baud 460800
```

Use a baud rate supported by the adapter and the board. A D121BAV test
completed at 460800 and failed at 921600.

To check the flash identity without writing anything:

```sh
weirdo info flash --baud 115200 --initiate
```

## How BOOT recovery works

A valid flash image can start before the ROM checks for a download request.
Persistent firmware samples the configured BOOT pin during early startup,
before UART0 claims PA0 and PA1. If BOOT is held, startup checks the ROM
build and branches to its upgrade entry.

That is why persistent builds require a `boot_button` in the board definition.
Weirdo generates the early startup hook from it, and `flash` rejects images
that lack the recovery marker.

The `2024-01-08` ROM build has hardware coverage. Entries for newer
SDK ROMs still need verification. With an unknown ROM build, holding BOOT
stops the board before the application starts.

## SD card recovery

The BOOT check lives in the first stage in flash. If an interrupted
first-stage update leaves nothing executable there, BOOT and RESET no longer
reach the ROM loader. You can then start a flash agent from an SD card.

This route requires a bootable SD interface on your PCB, a compatible ROM,
a checkout of the repository and an SD card. Weirdo does not create
recovery cards, and it never selects or formats a disk.

1. From the repository root, generate the recovery files into a new
   directory:

   ```sh
   sh docs/internal/development/tools/d121-recovery.sh /tmp/d121-recovery
   ```

   The script builds the SRAM flash agent from the checkout with weirdo's
   builder. It writes `RECOVER.AIC` and a `bootcfg.txt` containing
   `boot0=RECOVER.AIC`. It refuses an output directory that already exists and
   does not connect to the board. Set `WEIRDO_BIN` to use a locally built CLI.

2. Copy `RECOVER.AIC` and `bootcfg.txt` to the root of a FAT32 or exFAT SD
   card. This replaces any `bootcfg.txt` already on the card. Leave other
   files in place. Tests used an MBR-partitioned exFAT card.

3. Eject the card, insert it into the board and tap RESET without BOOT. The
   agent starts at 115200 baud with writes disarmed.

4. From your custom project, connect to the agent and raise its baud rate.

   ```sh
   weirdo info flash --attach --baud 115200
   weirdo info flash --attach --baud 115200 --set-baud 460800
   ```

5. Write firmware or a backup through the agent. Add `--attach --baud 460800`
   to each command:

   ```sh
   weirdo flash --bin factory.bin --attach --baud 460800
   ```

   From a project you can install an application instead, for example
   `weirdo --env flash flash --attach --baud 460800`.

6. Remove the card, then tap RESET to test normal boot and BOOT recovery.

Weirdo never makes a backup on its own. Only `dump` does. Keep verified dumps
and recovery files somewhere durable before you change the boot layout.

The script also accepts `--rom` as a second argument. That packages a minimal
payload that tries to enter the ROM loader instead of starting the flash agent.
This route is unqualified. Use the default flash agent payload for recovery.

## Errors and interrupted writes

A programming error stops the operation. Weirdo does not retry a write after a
lost or corrupt response. A completed flash does not make a later, interrupted
update safe. If an update is interrupted and BOOT with RESET still reaches
download mode, run the same `flash` command again. If download mode is no
longer reachable, use [SD card recovery](#sd-card-recovery).

## References

- [D12x user manual](https://aicdoc.artinchip.com/out/downloads/D12x_User_Manual.pdf),
  sections 7.3.6 and 8.1, documents the boot slots and clocks.
- [ArtInChip Luban-Lite](https://github.com/artinchip/luban-lite), inspected at
  `77fbe30dd2de366fae702ece84e1694153d94591`, supplies the QSPI register
  reference.
- The [Puya P25Q128H datasheet](https://www.puyasemi.com/en/h_series653/3180.html)
  documents the SPI commands and SFDP profile.

## Status

NOR identification (JEDEC and SFDP), full backup and verified programming have
run on one D121BAV setup. Persistent Rust, Arduino and MicroPython firmware has
booted after RESET. The software BOOT path reaches ROM stage 0, and SD agent
recovery has worked. Power loss during a flash program or erase pulse has not
been tested.

See the following records for test conditions.
[required BOOT recovery checks](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/validation/required-recovery-2026-10-28.md),
[persistent Arduino and MicroPython](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/validation/foreign-persistent-2026-10-28.md),
[runtime expansion](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/validation/runtime-expansion-2026-10-31.md)
and the [internal SD recovery procedure](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/firmware/d121/README.md#sd-recovery).
