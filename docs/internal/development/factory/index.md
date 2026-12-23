# Our factory

> [!NOTE]
> **This section is our runbook**
>
> These pages are how we at weirdware prepare boards before they ship. You don't
> need any of it to use weirdo or to program a board you own. We keep it public
> because it runs on the same code as the rest of this repo. Read along, or
> borrow the process for your own boards.

Every board we ship goes through one station before it's packed. The station
checks the chip, sets its option bytes, installs the welcome firmware, asks
that firmware for a self-test and writes one line to a log. A board that
fails any check is set aside with its chip UID.

Today that covers the [ch32-pico](../../../../boards/ch32-pico/README.md), Left Shift Logical's
CH32X035C8T6 board.

## Where things live

| What | Where |
| --- | --- |
| Welcome firmware source, one weirdo project per board | [`factory/<board id>/`](https://github.com/weirdparts/weirdo/tree/main/factory) in this repo |
| The station command | `weirdo provision`. It's hidden from `weirdo --help` because only the factory uses it |
| Pinned images and logs | The station computer, in `~/station/`. Not in git |

- [Factory firmware](firmware.md) — Building and pinning a welcome image, why the hash matters, and the images we've shipped.
- [Provisioning station](provisioning.md) — Running weirdo provision: setup, the checks, the log and option bytes.
