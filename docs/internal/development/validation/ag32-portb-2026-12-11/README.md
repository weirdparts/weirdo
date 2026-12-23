# Port-B writes and Port-A reads on Diretta Q32

A physical 512 × 18 RAM at X13Y4 accepted full-word writes on Port B
and synchronous reads on Port A at independent addresses. When A read the
address B wrote on the same rising edge, its output contained the old word.
A subsequent read returned the new word. Both ports used the 10 or 20 MHz MCU
bus clock from the board's 8 MHz crystal.

| Weirdo CLI build | Clock | Old-word snapshots | Wrong readbacks |
| --- | ---: | ---: | ---: |
| Native ALTA_BRAM9K | 10 MHz | 13,824 / 13,824 | 0 |
| Inferred Verilog | 10 MHz | 13,824 / 13,824 | 0 |
| Native ALTA_BRAM9K | 20 MHz | 13,824 / 13,824 | 0 |
| Inferred Verilog | 20 MHz | 13,824 / 13,824 | 0 |
| Inferred Verilog, bundled macOS arm64 package | 20 MHz | 13,824 / 13,824 | 0 |

The source maps an explicitly placed `ram_style="ag32_sdp18"` array to one
physical block. The netlist records separate nine-bit address buses, an
18-bit Port-B input, an 18-bit Port-A output and a single MCU clock. In
the former packer, DataInB[14] took X14Y4_SLICE12 and DataOutA[12] lost
its last reachable bridge site. The packer now checks the proposed write
pin assignments. If they would strand an output, it reserves the required
output bridges and rematches the write pins.

## Board procedure

The Rust firmware fills all 512 addresses for each of nine walking address
bits and eighteen walking data bits. It holds the write address fixed while
Port A reads every address in a coprime permutation. It also checks A while
B writes another word and reads the new value back through A.

For the collision check, the probe arranges three different values at every
trial: A's previous output, the old word at B's address, and the incoming
write. On the write edge it briefly selects B's address on A and captures
the synchronous read result. The next ordinary read checks the stored word.
The four address/data checks, the collision classifier and the later storage
check each ran 13,824 times per build. The control removes just the temporary
address selection. Every control snapshot then equals A's previous word,
while all five ordinary checks still pass.

Each `portb.uart` row gives the active mask followed by four error counts,
four snapshot counts (previous, old, new, other) and a final storage error
count. Raw UART records, RAM RTL, generated top, request, CLI logs, firmware
and exact fabric image are under each case. `main.rs` is common to the six
cases. `verify.py` checks the records and synthesized netlist offline.

## Two simultaneous writes at different addresses

A separate native design registers a second 18-bit data input. The CPU
sets both addresses and supplies independent data for the two ports.
One strobe then writes both words on the same rising clock edge.
Each trial primes both locations with different values from the upcoming
writes. The two addresses differ in one bit, rotated across all nine address
bits. The firmware reads both stored words back through Port A and checks its
read-first snapshot on the write edge.

At **each of 10 and 20 MHz**, all 13,824 pairs stored both expected words and
all 13,824 snapshots returned the old A word. The 20 MHz control ties WeA
low. Every expected A update then fails and all B updates still pass. See
`two-writes.rs` and the `two-writes-*` captures. This test covers different
addresses and full-word enables. Simultaneous physical writes to the same
word have no qualified outcome.

## Build and recovery

The R2 CLI built and loaded all images through Tigard into powered SRAM.
The standalone Apple Silicon archive has its own Yosys. Its digest is in
`local-package.json`. Its fixed-seed archive test reproduced the board-tested
20 MHz inferred image byte for byte. The normal multiseed CLI also loaded
a separately placed 20 MHz image from that archive. The R2 download predates
this profile. The source rejected a missing or different BEL, a 40 MHz bus
and read/write clocks on opposite edges.

The source and package runs ended by restoring original-cycle wbig12. Each
restore passed ten rounds of 1,000 parallel updates. This test covers the
Diretta Rust SRAM configuration. AG32 has no qualified C/C++, Embassy,
Arduino or MicroPython adapter for this workload. Independent RAM clocks,
power-on contents and Port-B byte masks have separate qualification needs.
