# Dual-port RAM on the fabric core clock

A Diretta native 512 × 18 RAM requested the fabric core clock on both ports.
The previous compiler selected it for Clk0 but left Clk1 on the processor
clock. Timing passed at both clock ratios. The hardware exposed two different
failure modes.

| Processor / fabric core | Old image | Corrected image |
| --- | --- | --- |
| 20 / 10 MHz | All 13,824 same-edge snapshots returned the new word | All 13,824 returned the old word |
| 10 / 20 MHz | 11,520 initial scan mismatches and 13,824 final stored-word mismatches | Both scans had zero mismatches and all 13,824 snapshots returned the old word |

Both experiments target X13Y4 on the HSE8 board. Each before/after pair
uses the same firmware, Verilog and placement. The configuration differs
only at file byte 69945 (XOR 0x11) and the four checksum bytes. The change
moves the second input from global buffer 5 to buffer 1. Port A and Port B
now see the same fabric core clock. The processor continues to use buffer 5.

The probe primes A with a different address, writes a new value through B,
captures A on the write edge, then reads the stored value. It walks all nine
address bits and eighteen data bits using 512 addresses per pattern. Each
UART row reports the mask, four pre-collision error counts, four collision
categories (previous, old, new, other), and the final stored-word error count.
The expected row has 13,824 in the old category and zero in the other eight.

Both fixed-seed regressions reproduce hardware-tested images. Each uses the 10 MHz processor and 20 MHz core. The
packaged runs use fresh normal CLI projects, native and inferred RAM, and
the standard R2 SRAM runner. Use the retained project settings, RAM source,
and Rust probe to repeat them. Run `python3 verify.py` here to check the
configuration differences, readbacks, fixture digests and wbig12 restoration.
The four refusal cases exercise a different site, a 40 MHz core, lane-masked writes
and two writers on the separate core clock. All remain outside this profile.
The bundled Apple Silicon archive resynthesized ten RAM fixtures. Its SHA-256
appears in `local-package.json`. Qualification used Rust without an executor
and powered SRAM.
