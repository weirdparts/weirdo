# Provisioning station

`weirdo provision` is the end-of-line step for
[ch32-pico](../../../../boards/ch32-pico/README.md) boards, and for other CH32 boards with a USB
console. You run it on a station computer, plug in boards one at a time, and
it tells you PASS or FAIL for each and logs the result.

> [!CAUTION]
> **Before you ship boards**
>
> Two items are still open:
>
> - **USB ID.** The ch32-pico definition still uses the pid.codes test pair
>   `1209:0001`, which must not ship. Allocate a PID and set it in both `[usb]`
>   and `[upload]`. See [before shipping](#before-shipping).
> - **Pass ranges.** The VDD band of 3135 to 3465 mV (3.3 V ± 5 %) and the
>   VBUS band of 4400 to 5600 mV await sign-off. They are `VDD_MV` and `VBUS_MV`
>   in
>   [`crates/weirdo/src/provision.rs`](https://github.com/weirdparts/weirdo/blob/main/crates/weirdo/src/provision.rs).
>   The one board tested so far read 3380 mV and 5346 mV.

## What it does to each board

1. Waits for the board. That is either a blank chip's ROM loader or a running
   weirdo application, which the station asks to enter the ROM over 1200
   baud.

2. Checks that the ROM reports the board definition's chip (`CH32X035C8T6`).

3. Reads the option bytes. It refuses the board unless read and write
   protection are off. If PA21's RST/GPIO function differs from the board
   definition (new chips have it as a GPIO), it writes RST_MODE and reads it
   back.

4. Installs the welcome firmware and verifies it through the ROM.

5. Waits for the board to re-enumerate. It opens the serial port with the
   board's USB VID/PID and the chip UID as serial number, and asks the firmware
   for its self-test.

6. Applies the pass bands, prints PASS or FAIL, and appends a line to a CSV
   log.

Steps 2 to 4 share one ROM connection. The checks and any option-byte write
finish before the station erases anything. Apart from listing serial
ports, the only USB devices it opens are the WCH ISP device (`1a86:55e0`) and a serial port with
the board definition's VID/PID.

## Set up the station

You need:

- A computer with weirdo installed (`cargo install --path crates/weirdo --locked`
  from a checkout). Nothing else attached may use the board's VID/PID or
  appear as a WCH ISP device. The station handles one board at a time and
  refuses to choose between two.
- A USB-C cable or socket for the board, ideally on a port with a USB power
  meter. Leave the headers unconnected.
- Optionally, a fixture (below).

- A pinned welcome image such as `~/station/welcome-1.elf`. See
  [factory firmware](firmware.md) for building one and why it must stay
  the same file for a whole batch.

Without `--image`, `provision` builds the welcome firmware from the weirdo SDK's
`factory/<board>` before it starts waiting. That image's hash depends on where
the SDK sits on disk, so production runs always pass `--image`. Weirdo refuses
an image built for any other project or board definition before it touches
USB.

## Getting boards into the loader

A blank CH32X035 starts its ROM loader at power-up and keeps it for about 10
seconds. Then it falls through to the empty application and goes silent until
the next power-up. `provision` polls for the loader and starts programming as
soon as it appears. New boards need no fixture. Start the command, then plug
the board in.

BOOT is the fallback. Use it for boards with broken or non-weirdo firmware, or
when you miss the 10-second window. BOOT (SW2) pulls D+ (PC17) up through
4.7 kΩ. Hold it while you plug the board in, then release it once the station
reports the board. A RESET press does not run the ROM's check. Only power-up
does.

### Fixture

A fixture can do the same job as BOOT. It holds D+ high at power-up through
about 4.7 kΩ to 3.3 V, with a pogo pin on the BOOT side of SW2 or on D+, and
releases it within a second or two.

> [!CAUTION]
> Do not hold D+ high permanently. Weirdo firmware for this board also checks D+
> at every reset (`[boot_button]`), so the board enters the ROM instead of
> starting.

Optional pogo pins on the SDIO and SDCK pads (TP1/TP2, PC18/PC19) let a
WCH-Link recover a board that no USB route reaches, for example one with read
protection set. Weirdo has no SWD backend, so use WCH's tools.

## Provision one board

```sh
weirdo provision --image ~/station/welcome-1.elf --log ~/station/boards.csv
```

The command waits up to 60 seconds (`--wait SECONDS`) for a board, provisions
it, prints the result and exits with status 0 only on PASS. It does not
prompt.

## Run a production batch

```sh
weirdo provision --loop --image ~/station/welcome-1.elf --log ~/station/boards.csv
```

1. Start the command. It prints `Plug in the next board`.

2. Plug in a board. A blank board needs no button.

3. Wait for `==== PASS ====` or `==== FAIL ====`, with one line per check.
   The LED keeps blinking at 1 Hz on a passing board.

4. Unplug the board. Put failures aside with their UID.

5. The station prints running totals and waits for the next board. It never
   provisions the same board twice, because it first waits until you unplug
   the previous one.

6. Type `q` and Enter to finish. The summary counts passes and failures, and
   the exit status is non-zero if any board failed.

With `--loop`, the station waits for each board indefinitely unless you pass
`--wait`.

`--erase-first` erases all code flash, including the 2 KiB data partition, on
the same ROM connection before programming. Use it for returned boards.

`provision` accepts `--board` for another board definition, but not `--env`,
`--port` or `--device`. It builds and checks images against the SDK's
`factory/<board id>` and finds each board itself. A local board definition
whose id has no factory project selects one with `--factory`, for example
`--board ./my-pico.toml --factory ch32-pico`.

## Checks and failures

| Check | Passes when | A failure usually means |
| --- | --- | --- |
| `chip` | The ROM answered and reports the board's chip | Wrong part fitted, wrong `--board`, or ROM entry failed (if the board runs non-weirdo firmware, replug with BOOT held) |
| `option_bytes` | RDPR `a5 5a`, WRPR `ff ff ff ff`, USER/nUSER complements, PA21 as declared (after the station's write, if one was needed) | Protection is set, or the RST_MODE write did not read back. The station erased nothing. See [option bytes](#option-bytes) |
| `flash` | Program and verify passed | USB fault during programming; repeat once, then set the board aside |
| `usb` | A port with the board's VID/PID and the UID as serial appeared within 15 s | Firmware did not start, a USB D+/D- fault, or host driver trouble |
| `identity` | The self-test arrived and reports this board and this UID | Firmware not answering `?`, or an image for another board |
| `vdd` | 3135 to 3465 mV (3.3 V ± 5 %) | Buck regulator fault or a loading short on 3V3 |
| `vbus` | 4400 to 5600 mV | Divider (R1/R2) or PB0 fault, or a weak USB port |
| `led` | The LED pad reads high when driven high and low when driven low | PB3 shorted, LED or resistor fault |
| `reset` | No crash report and no watchdog reset | The welcome firmware crashed, or a returned board carried a crash record from its old firmware (run again) |

VDD and VBUS are uncalibrated. VDD comes from the internal 1.2 V reference,
and VBUS from VDD and the /11 divider. The bands are wide on purpose. The
firmware prints its own verdicts on the terminal. The station ignores them,
recomputes from the raw values and logs its own result.

The LED test reads the pad back from GPIO INDR while driving it. It catches a
pad shorted to a rail but not an open LED, so check the blink by eye.

## Log format

The station appends one CSV line per board to `--log` (default
`provision-log.csv`). It writes the header to a new file and refuses a file
with a different header.

| Column | Contents |
| --- | --- |
| `timestamp` | UTC, ISO 8601 |
| `uid` | 64-bit chip UID from the ROM, as `weirdo --device` uses it |
| `chip` | Part reported by the ROM |
| `option_bytes` | 12 bytes as read, hex: RDPR nRDPR USER nUSER, DATA0 nDATA0 DATA1 nDATA1, WRPR0 to WRPR3 |
| `option_bytes_written` | The 12 bytes written and read back, or empty if the station wrote nothing |
| `image_sha256` | SHA-256 of the programmed bytes (the `.bin` written next to the ELF) |
| `firmware` | Firmware version reported by the self-test, such as `welcome/1` |
| `vdd_mv`, `vbus_mv` | Self-test measurements |
| `check_chip` to `check_reset` | `PASS`, `FAIL` or `SKIP` (not reached) for each check above |
| `overall` | `PASS` only if every check passed |
| `detail` | Why checks failed |

New ch32-pico boards read `a55a1fe000ff00ffffffffff`. That is no protection
and USER `1f`, PA21 as a GPIO. The station writes `a55a07f800ff00ffffffffff`,
USER `07`, which makes PA21 the RST input with the 128 µs filter.

## Option bytes

New CH32X035C8T6 chips arrive with protection off and PA21 as a GPIO
(USER `1f`). The ch32-pico needs PA21 as the RST input for SW1 and for "hold
BOOT, press RESET". When RST_MODE differs from the board definition, the
station changes only RST_MODE, with the 128 µs filter. It sends RDPR, DATA and
WRPR back as read, then reads the result back on the same ROM connection
before erasing. It writes once and never retries. The new setting takes effect
at the chip's next reset.

If the read-back does not match, the board fails `option_bytes` and the
station erases nothing. If the ROM acknowledged the write but still reports
the old bytes, unplug the board and provision it again. The station reads the
option bytes afresh and does not write again if they now match. If a board
still fails, read it with `weirdo option-bytes` (see
[option bytes](https://docs.weirdware.net/chips/ch32x035/option-bytes/)).

The station never writes a read- or write-protected board, and weirdo never
clears protection. Protected boards need a WCH-Link on SDIO/SDCK.

## Re-provisioning and factory reset

Plug in a board running weirdo firmware with the board's USB identity, and the
station enters its ROM loader over 1200 baud. A board with other firmware
needs BOOT held while you plug it in. Use `--erase-first` to remove the
previous application and its stored data.

`weirdo erase --yes` erases all code flash and resets the board, returning it
to blank. The board then stays silent on USB until its next power-up, when the
ROM loader appears for about 10 seconds. Without `--yes` it explains this and
opens nothing. In a project directory it selects the board as `weirdo flash`
does. Elsewhere it uses `--board` (default `ch32-pico`).

## Before shipping

The ch32-pico definition uses the pid.codes test pair `1209:0001`, which is
not for distributed devices.

1. Get a product ID, for example from [pid.codes](https://pid.codes), which
   allocates PIDs under VID `0x1209` to open hardware projects.

2. Put it in
   [`board-definitions/ch32-pico.toml`](https://github.com/weirdparts/weirdo/blob/main/board-definitions/ch32-pico.toml)
   under both `[usb]` (the identity new firmware enumerates with) and
   `[upload]` (the identity weirdo looks for to request ROM entry).
   `provision`, `flash` and the welcome firmware all read it from there.

3. Boards already provisioned with the test pair keep it until you reflash
   them. While migrating, keep `[upload]` at `1209:0001` in a local
   definition, or use BOOT.

Then confirm or change the VDD and VBUS pass bands above.

The welcome banner links to the board's hardware repository and prints its
revision (`DOCS_URL` and `BOARD_REV` in
[`factory/ch32-pico/src/main.rs`](https://github.com/weirdparts/weirdo/blob/main/factory/ch32-pico/src/main.rs)).
Bump `BOARD_REV` along with `BOARD_REVISION` in the hardware repository's
`hardware/design.py`.

## Status

The first batch, on 2026-11-11, passed 19 of 19 ch32-pico boards with
`welcome-1.elf`. Every chip read `USER 1f` and the station wrote `07`. VDD read
3300 to 3377 mV and VBUS 5258 to 5357 mV.

Before that, on one ch32-pico, `weirdo provision --erase-first` passed all nine checks on a
board running other firmware (VDD 3380 mV, VBUS 5346 mV, USB serial matching
the ROM UID). After `weirdo erase --yes`, `weirdo provision` with a plug-in
and no BOOT press also passed all nine. Two earlier blank-board attempts timed out
because the replug fell outside the 60 s wait. See the
[ch32-pico validation record](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/validation/ch32-pico-2026-11-11.md#pioc-touch-keys-and-provisioning).
