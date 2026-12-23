# Factory firmware

The welcome firmware is what a new board runs when someone first plugs it in.
On the ch32-pico it flashes the LED three times, blinks once a second, prints a
banner when a terminal connects, and answers `?` with a self-test line for the
station.

Each board's welcome firmware is its own weirdo project in
[`factory/<board id>/`](https://github.com/weirdparts/weirdo/tree/main/factory).
The directory name matches the board definition's id, and the project has one
environment, `welcome`, which is also its default. `weirdo provision` finds
the project by the board's id.

## Cutting an image

1. If the banner or the self-test output changed, bump `FIRMWARE` at the top
   of the firmware's `src/main.rs`, for example `welcome/1` to `welcome/2`.
   The station logs it from the self-test's `fw` field.

2. Build it from a clean checkout of `main`:

   ```sh
   cd factory/ch32-pico
   weirdo sync
   weirdo build
   ```

3. Copy the ELF to the station under the next free number. Don't overwrite
   an old one.

   ```sh
   cp target/weirdo/welcome/riscv32imc-unknown-none-elf/release/welcome ~/station/welcome-2.elf
   ```

4. Start the station with the new image and a new log file. The station
   prints the image's SHA-256 when it starts. Keep one image per log.

   ```sh
   weirdo provision --loop --image ~/station/welcome-2.elf --log ~/station/boards-welcome-2.csv
   ```

5. Add a row to [the images table](#images-weve-shipped) and keep a copy of
   the ELF somewhere other than the station.

## Why the pinned file matters

The ELF file is the artifact, not the commit it came from. The compiler embeds
the checkout's absolute paths in the image, so the same source built in a
different directory gives different bytes. The station logs the SHA-256 of
the bytes it writes, the `.bin` next to the ELF, so a rebuilt image shows up as
a different `image_sha256` even when it behaves the same.

We measured this on 2026-11-11, all with the same weirdo:

| Build | Size | SHA-256 |
| --- | --- | --- |
| `examples/ch32-pico` at `ed8242f`, in the station's checkout | 31428 bytes | `9867f034…` |
| The same commit in `/tmp` | 31400 bytes | `9daf533b…` |
| `factory/ch32-pico` at `ceb7ad9`, in the station's checkout | 31420 bytes | `f43fc299…` |
| `weirdo provision` with no `--image`, built from the SDK cache | 31656 bytes | `77797fa6…` |

A rebuild in the same directory with the same weirdo does give the same
bytes. That's how we checked `9867f034…`. Anywhere else, don't expect a match.
So we pin the file, back it up, and always pass `--image` in production.

> [!NOTE]
> Stripping the checkout path at build time would make any clone of a commit
> give the same bytes. That isn't done yet.

## Images we've shipped

| Image | Board | `fw` | `.bin` SHA-256 | Built from | Used |
| --- | --- | --- | --- | --- | --- |
| `welcome-1.elf` | ch32-pico | `welcome/1` | `9867f034c22e9731f43e567117d9ed8f17971299fb6b662bfe9e076e8e81f8b8` | `examples/ch32-pico/src/bin/welcome.rs` at `c1a9102`, before the move to `factory/`. Rebuilt byte for byte at `ed8242f` | 2026-11-11, 19 boards |

## Adding a board

A new `factory/<board id>/` project needs:

- A board definition with a USB CDC console and a `[usb]` identity. The
  station finds the running firmware by that VID/PID and the chip UID as its
  USB serial number.
- A `welcome` environment as the project's default.
- Firmware that answers `?` on the console with one line starting with
  `WEIRD-SELFTEST ` and then JSON. The station reads `v` (must be `1`),
  `board`, `fw`, `uid`, `vdd_mv`, `vbus_mv`, `led.high`, `led.low`, `reset`,
  `reset_flags` and `crash`. The ch32-pico firmware is the reference.

The VDD and VBUS pass bands are `VDD_MV` and `VBUS_MV` in
[`crates/weirdo/src/provision.rs`](https://github.com/weirdparts/weirdo/blob/main/crates/weirdo/src/provision.rs).
They're set for the ch32-pico and apply to every board today, so a second
board with different rails needs per-board bands first.
