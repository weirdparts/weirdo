# Two writes and one synchronous read on Diretta

The `ag32_2w1r18` memory style maps two full-word write ports and one
synchronous read to a single 512 × 18 block at X13Y4. Both write ports have
their own data, address and enable. Port A supplies the read address. On
the same clock edge the RTL can read the old word and write both distinct
addresses. For two writes to the same address, the later nonblocking
assignment in the clocked process determines the stored value.

The mapper implements physical Port-B priority with an address comparison
and write-enable gate. It declares that priority to Yosys so the mapper
can preserve source ordering. Equal-address writes with two different data
values therefore never require two active physical writes to the same
cell. The reverse-order fixture checks the opposite source priority.

## What the board checked

At each of nine walking address bits and eighteen walking data bits, the
Rust firmware visits all 512 addresses. It primes a distinct A/B address
pair, supplies independently generated 18-bit data for each, strobes both
writes together and reads both locations back through A. The write-edge
snapshot must still show A's old contents. A separate A-only write checks
that B retains its contents, followed by a write with both ports disabled.

For the equal-address test, the firmware supplies three different words:
the old contents, the incoming A word and the incoming B word. It checks
the synchronous old-word snapshot and classifies the stored word. Reversing
only the two RTL write statements reverses the expected winner on every
trial. Each run covers 13,824 distinct-address writes and 13,824 equal-address
write requests, plus the separate enable and storage checks.

| RTL write order | Source engine | Standalone macOS arm64 archive | Stored word on an address match |
| --- | --- | --- | --- |
| A then B | 10 and 20 MHz | 10 and 20 MHz | B in 13,824 of 13,824 trials per run |
| B then A | 20 MHz | 10 and 20 MHz | A in 13,824 of 13,824 trials per run |

All runs used the R2 CLI, one 8 MHz HSE Diretta Q32, MCU bus clock, Rust
and Tigard SRAM loading. `local-package.json` identifies the archive with
its bundled Yosys. The managed R2 download predates this feature. Each
group ended by restoring original-cycle wbig12 and checking 10,000 updates.

## Replaying the evidence

Run `python3 verify.py` in this directory. It checks all UART rows, file
digests, clock and source order, and both recorded Yosys netlists. Each
fixed-seed regression reproduces its source-engine 20 MHz board image.
The archive smoke test builds the same fixtures from Verilog.

The fourteen UART counters record two priming errors, three distinct-address
snapshot counts (old, new, other), two stored-word errors, A-only A and B
errors, a disabled-write error, an equal-address snapshot error and three
equal-address stored-word counts (B, A, other). The probe writes all cells
before use. Test scope is one clock domain at 10 and 20 MHz. Independent
clocks, dynamic masks and physical same-cell write contention require separate
evidence. C/C++, Embassy, Arduino and MicroPython have no qualified AG32
adapter for these SRAM runs.
