---
title: "Option bytes"
---

The user option bytes hold read protection (RDPR), flash write protection
(WRPR), two data bytes and the USER byte. USER holds the IWDG start mode,
reset on STOP and STANDBY entry, and RST_MODE. On the LQFP48 part, RST_MODE
decides whether PA21 is the RST input, with a 128 µs, 1 ms or 12 ms filter, or
a GPIO.

`weirdo option-bytes` reads and decodes them through the ROM loader. The only
field it changes is RST_MODE.

:::caution
Reading is hardware-tested. Writing has not been run on hardware yet.
:::

## Read the option bytes

Get the board into the ROM loader first, with BOOT at power-up or through the
running application:

```sh
# With the ROM loader running:
weirdo option-bytes
# Or ask the running application to enter the ROM first:
weirdo --port /dev/cu.usbmodemSERIAL option-bytes --initiate
```

Read your own chip before planning a change. For example, `USER 07`
selects RST with a 128 µs filter. `USER 1f` selects GPIO.

## Make PA21 a GPIO

This applies only to custom CH32X035C8T6 boards. Chiare uses the QFN28
package. Keep a working route into the ROM that does not depend on PA21.

1. Start a custom LQFP48 project or open the existing project.

   ```sh
   weirdo init app --custom --chip ch32x035c8t6 --runtime rust
   cd app
   ```

2. Edit `boards/custom.toml`. This example assumes an active-low button on PA21.

   ```toml
   [option_bytes]
   reset_pin = "gpio"   # or "reset"

   [pins.user_button]
   pin = "PA21"
   active_high = false
   ```

3. Enter the ROM loader and preview the change. Without `--write`, weirdo
   writes nothing:

   ```sh
   weirdo option-bytes --reset-pin gpio
   ```

4. Write it:

   ```sh
   weirdo option-bytes --reset-pin gpio --write
   ```

5. Unplug and reconnect the board. The new setting applies from the next
   reset. Enter the ROM again and run `weirdo option-bytes` to confirm.

With `reset_pin = "gpio"`, weirdo accepts PA21 as a board pin and the Arduino
runtime offers pad 21.

`[option_bytes]` is part of the image identity, so weirdo will not flash an
image built for one setting under the other. Before it erases anything,
`weirdo flash` reads RST_MODE on the same ROM connection. If the chip differs
from `reset_pin`, it stops and prints the `option-bytes` command that fixes
it. Weirdo skips this comparison for boards without `[option_bytes]`.

### Check the reset circuit

If a button connects PA21 to ground, configure the pin as an input with
a pull-up. Driving it high would short the output to ground when pressed.
Once PA21 is a GPIO, pressing that button cannot reset the chip. Use
[BOOT at power-up](https://github.com/weirdparts/weirdo/blob/main/docs/reference/chips/ch32x035/usb-and-recovery.md#boot-at-power-up)
if your board has a D+ pull-up button.

## Restore the RST input

1. Enter USB ISP using your board's independent recovery path. Confirm
   that `weirdo ports` lists a USB ISP device.

2. Run `weirdo option-bytes` and check that the read succeeds.

3. Run `weirdo option-bytes --reset-pin reset --write`. Add
   `--reset-delay 128us`, `1ms` or `12ms` to choose the filter. By default it
   keeps the current one, or 128 µs.

4. Unplug and reconnect. Enter the ROM again and run `weirdo option-bytes` to
   confirm.

5. Switch the board definition back to `reset_pin = "reset"`, or delete
   `[option_bytes]` and the PA21 pin.

If the ROM does not enumerate with BOOT held at power-on, or the option bytes
stay wrong, rewrite them over SDIO/SDCK with a WCH-Link and WCH's tools. SWD
does not depend on RST_MODE. Weirdo has no SWD backend, though, and no one has
tested this route on either X035 part.

## What weirdo will and will not write

Every run reads and decodes first. `--reset-pin` prints the change without
writing it. `--write` writes once, reads back and reports. Weirdo never
retries a failed or unverified write.

The ROM's write command rewrites the RDPR, DATA and WRPR words along with
USER, so weirdo sends them back exactly as read. It refuses to write if:

- read or write protection is set
- any complement byte (nRDPR, nUSER, nDATA0, nDATA1) does not match
- the board is not a `ch32x035c8t6` board, or the ROM does not report
  CH32X035C8T6 (QFN28 boards can only read)
- you ask for `--reset-pin gpio` and the board definition does not declare
  `[option_bytes] reset_pin = "gpio"`

It never changes read or write protection, or the IWDG, STOP or STANDBY bits.

The decoding follows WCH's SDK (`FLASH_UserOptionByteConfig`). If the ROM
reports a USER byte whose nUSER is not its complement, weirdo prints the raw
bytes and refuses both writes and the flash check above.

## Status

A read on CH32X035C8T6 returned `USER 07` with consistent complements.
Writes, persistence across a power cycle and the mismatch check still
need hardware verification. See the
[option-byte record](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/validation/ch32-option-bytes-2026-11-11.md).
