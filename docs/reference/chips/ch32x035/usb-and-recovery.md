# Flashing and recovery

Every CH32X035 has a USB loader in ROM, which WCH calls USB ISP. This page
calls it the ROM loader. Weirdo programs internal flash through it, so a USB
cable is all you need. This page covers updating a running board, every way
into the ROM loader, crash reports and returning a board to blank.

## Update a running board

A board running weirdo firmware with a USB console enters the ROM loader by
itself. Close any terminal on the board's port, then run:

```sh
weirdo flash
```

If no board is in the ROM loader yet, `weirdo flash` looks for the
application's serial port, opens it at 1200 baud and waits for the loader to
appear. Your new image replaces the old one, and the next `weirdo flash` works
the same way.

To pick a port, or to request ROM entry as a separate step:

```sh
weirdo ports
weirdo --port /dev/cu.usbmodemSERIAL monitor
# Close the terminal before requesting ROM entry.
weirdo --port /dev/cu.usbmodemSERIAL info --initiate
# Already in ROM: select the chip by the UID that info reported.
weirdo --device CHIP_UID flash
```

`flash --initiate` requests entry and programs in one command. `--port`
selects the running CDC application, and `--device` selects a chip already in
the ROM loader. Weirdo refuses an ambiguous selection. A WCH ISP VID/PID alone
does not identify a chip model or board pinout. The ISP helper therefore also
checks the chip the ROM reports against the board definition's `chip`.

## Ways into the ROM loader

| Route | What it needs | Works with broken firmware |
| --- | --- | --- |
| [1200-baud request](#1200-baud-request) | Running weirdo firmware with the USB console and interrupts enabled | No |
| [BOOT at power-up](#boot-at-power-up) | A button that pulls D+ (PC17) up | Yes |
| [BOOT held through RESET](#boot-held-through-reset) | `[boot_button]` in the board definition and firmware that runs `board::init()` | No |
| [Blank chip](#blank-chip) | An erased or new chip; plug it in | Not applicable |
| [Crash loop](#crash-loop-recovery) | Three crashes in a row in weirdo firmware | Yes, if `board::init()` runs |
| [SWD](#swd) | A WCH-Link on PC18/PC19 and WCH's tools | Yes, and it is the only route for read protection |

### 1200-baud request

Opening the CDC port at 1200 baud requests ROM entry. The USB interrupt
handler completes the control transfer, disconnects USB and resets into the
ROM. The application does not need to poll USB for this.

The request still needs executable firmware with interrupts enabled. It cannot
recover an erased application, an early startup fault or code that masks
interrupts for good. A running watchdog does not interfere, because a reset
into the ROM loader stops it.

### BOOT at power-up

A button that pulls D+ (PC17) up at power-on lets the ROM loader start
even if the application cannot boot.

1. Start `weirdo flash` (or `weirdo info`). Without `--initiate` it waits up
   to 60 seconds for a loader.

2. Hold BOOT while you connect USB power.

3. Release BOOT.

This works with erased, broken or foreign firmware. The ROM checks D+ only at
power-on. The loader exits after about 10 seconds without host activity, so
start the command first.

If a board's option bytes make PA21 a GPIO, RESET no longer works, and this is
the only button route left. See [option bytes](../../../src/content/docs/chips/ch32x035/option-bytes.md).

### BOOT held through RESET

A pin or software reset restarts the chip in the section that the flash
`BOOT_MODE` selects, normally the application. It skips the ROM's D+ check.
Without help from firmware, BOOT held through RESET does nothing.

Declare the button in the board definition and weirdo firmware does the check
itself:

```toml
[boot_button]
pin = "PC17"
active_high = true
```

The generated `board::init()` then reads D+ before clocks and USB start. It
enters the ROM loader when BOOT is held through any reset. The button must be
the D+
pull-up (`pin = "PC17"`, `active_high = true`), and the board needs a USB
console. Only declare this if the button is wired to D+.

> [!CAUTION]
> Do not hold D+ high permanently, for example from a fixture. Firmware with
> `[boot_button]` then enters the ROM at every reset instead of starting.

### Blank chip

A blank chip, new or after `weirdo erase --yes`, needs no button. Its ROM
offers the loader for about 10 seconds after every power-up. Then it falls
through to the empty application and stays silent on USB until the next
power-up. A software reset does not reopen the window.

Start `weirdo flash` first, then plug the board in:

```sh
weirdo flash
# now connect USB
```

### SWD

Keep an SWD programmer that works on its own for the cases USB cannot reach:
read protection, interrupted programming and firmware that hangs before
`board::init()`. SWD uses PC18 (SDIO) and PC19 (SDCK). Weirdo has no SWD
backend, so use a WCH-Link with WCH's tools. SWD does not depend on the
RST_MODE option bits. No one has tested this route on either X035 part yet.

## Crash reports

USB images handle CPU traps. The `panic-handler` feature, which the templates
use, also handles panics. Either handler records the cause in RAM that
survives a reset, then restarts the chip. On the next boot, `crash::take_report()` returns
one line:

```text
TRAP mcause=0x00000002 mepc=0x00001e6e ...
PANIC at src/main.rs:12
```

Decode the `mepc` address to a source line with the exact ELF that crashed:

```sh
weirdo monitor --elf target/weirdo/prototype/riscv32imc-unknown-none-elf/release/app
```

Print the report once a terminal has connected and settled. Hosts can discard
input that arrives while a port is opening. On macOS, weirdo's own serial open
flushes it.

Watchdog resets count as crashes too. The generated `board::init()` first calls
`crash::boot()`, which records an IWDG reset as `WATCHDOG reset`. USB cannot
interrupt a hang with interrupts masked. If you start the watchdog early with
`watchdog::Instance::take()`, that hang becomes recoverable too.

Panic locations cost about 2 KiB of flash. If you need the space, use
`panic-halt` instead and keep the trap handler. You lose panic crash reports.

## Crash-loop recovery

If the device crashes three times in a row and nothing takes the report, it
enters the ROM loader instead of restarting the application. This works even
if the crash happens before USB starts. Reflash it before the ROM's own
timeout returns to the application:

```sh
weirdo --device CHIP_UID flash
```

Observed timeouts ranged from about 11 seconds on C8T6 to a minute on
G8U6. A BOOT button avoids the race.

Crash-loop entry does not cover a hang without a running watchdog, code that
hangs before `board::init()`, an erased image, interrupted programming or
power loss. Keep SWD available for those.

## Erase a board

`weirdo erase --yes` erases all code flash, including any data partition, and
resets the board. The board is then blank. It stays silent on USB until its
next power-up, when the ROM loader appears for about 10 seconds.

```sh
weirdo erase --yes
```

Without `--yes`, the command explains what it would do and opens nothing.
Run it from the project directory so it selects the local board definition.
Add `--initiate` to request ROM entry through the running application first.

## What the ROM loader cannot do

- `weirdo flash` takes checked ELF images, not `--bin`.
- The ROM loader has no code-flash readback, so `weirdo dump` is unavailable.
  Use an SWD programmer for a backup.
- It cannot run an image from SRAM, so `weirdo run` is unavailable.
- A successful ROM query proves the USB link works. It does not prove that
  programming, or recovery with replacement firmware, will succeed.

`weirdo info flash` prints the configured flash layout.

## Build paths and Rust flags

CH32 builds remap the project, Cargo registry and git checkout paths, so panic
locations and images do not contain host paths. Weirdo passes Rust flags
through `CARGO_ENCODED_RUSTFLAGS`, which replaces `rustflags` from
`.cargo/config.toml`. Add your own flags with the `RUSTFLAGS` environment
variable instead.

## If the console stops answering

A board can stay enumerated but stop answering its serial port, and then
1200-baud entry fails. One board did this after about an hour idle, and a USB
bus reset restored it. When the ROM loader does not appear, `weirdo
--initiate` now resets only the selected application device and retries once.
If entry still fails, unplug the board, reconnect it and try again.

## Status

On G8U6, Rust and Embassy hardware tests cover flash and
verify through the ROM loader, 1200-baud entry (also with the executor
stalled), crash reports and crash-loop ROM entry.

On C8T6, hardware tests cover the ROM chip check, flash and verify,
1200-baud entry (also from firmware with a running watchdog), crash-loop
entry, BOOT at power-up, BOOT through RESET with `[boot_button]` and the
blank-chip window.

In a C8T6 test, the bus-reset retry recovered a CDC console that had stopped
answering about a minute after a burst of resets and reconnects (2026-11-11).
The first 1200-baud request got no response. The bus reset and retry then
entered the ROM loader. No one has tested SWD on either part yet.

See [status](status.md) and the
[G8U6 USB recovery record](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/validation/ch32x035-usb-recovery-2026-11-05.md).
