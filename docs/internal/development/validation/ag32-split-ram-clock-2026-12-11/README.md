# Two external clocks on Diretta block RAM

Each of the four Q32 block RAM sites stored and returned 512 distinct 18-bit
words with independent external write and read clocks. The writer stopped
before the reader started. Supra 2026.03.b0 placed the block at X13Y1,
X13Y2, X13Y3 or X13Y4 with seed 666. Each site has its own matching and
deliberately mismatched readback design, raw image, route extract and capture.

| Image | D4 transitions during reads | D4 transitions during error report |
| --- | ---: | ---: |
| Correct comparator, each site | 512 | 0 |
| Comparator with one inverted bit per word, each site | 512 | 512 |
| X13Y4, correct comparator with only the BRAM read clock redirected | 512 | 511 |

## Repeat the measurement

Use powered SRAM with the [Diretta RC loader](../ag32-clock-oracles-2026-12-09/uart-pin-clock/loader/). Tigard UART TX supplies PIN21,
Tigard SRST supplies PIN5 using the [GPIO control configuration](../ag32-pin-gate-2026-12-10/tigard-enable-control.cfg),
and Saleae D4 samples PIN14 at 10 MS/s with the 3.3 V threshold.
Hold both inputs low during loading. The OpenOCD records include the 99,944-byte
image, 532-byte loader, CPU state and fabric status word. Release UART break
and send 1,024 bytes of 0xff at 115,200 baud, then hold the line in break
again. This fills the array twice without a read edge. Pulse PIN5 513 times,
pause at least 0.8 seconds, then pulse it another 520 times. Each pulse uses
at least one millisecond high and one millisecond low.

The first burst on D4 acknowledges the reads. The comparator accounts for
the one-edge read latency and toggles D4 once per wrong word during the second
burst. With the read port redirected to the stopped writer clock, one of the
512 expected words matches the held output. The other 511 fail. Each run
ends with ten checked wbig12 rounds of 1,000 updates.

The vendor routes assign buffer 0 to the first tile clock input and buffer
1 to the second. The X13Y4 control changes only the second selector and the
image checksum. Run `python3 verify.py` here to check the nine edge traces,
restore records and selector edit. The Rust encoder regression checks the
selector bits at all four coordinates against the measured images.

The ordinary source build of this two-pin design still refuses multiple
whole-device clock owners. The exact RTL and diagnostic are in `two-pin-source/`.
A separate processor-clock/PIN21 test in `source-control/` reached the same refusal. General
source routing and timing analysis for independently clocked endpoints remain
open. The measurements used separated write/read intervals and do not
establish behavior for asynchronous accesses to the same word.
