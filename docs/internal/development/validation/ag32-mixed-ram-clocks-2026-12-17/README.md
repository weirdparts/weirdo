# Q32 RAM round trips across two clocks

The Diretta v0 returned data through two, three and four 512 × 18 banks
in one design. One set of banks takes writes from the 10 MHz system clock
or IO5 and reads on PIN21. The return banks reverse those assignments.
PIN21 ran at 6 MHz. The IO5 test used individual pulses.

The [two-bank example](../../../../../crates/weird-agrv2k/tests/fixtures/fabric/mixed-sys-12/top.v)
contains a complete checker. For a normal CLI project, use the
[external clock configuration](../../firmware/ag32-toolchain/rust-toolchain.md).
Check for `pin_clock.per_site_clock_order` and `pin_clock.max_split_arrays`
in the engine capabilities. Select `ag32_split18` on each array, with
distinct BELs at X13Y1_BRAM through X13Y4_BRAM. Use synchronous A reads
and full-word B writes. Each port's address, enable and data come from
its own clock domain.

## What changed

The engine records which input of each RAM uses the second clock and
checks the assignments again after placement. An output belongs to its
reader's domain. It can feed the writer of another bank on that same
clock. Combinational paths retain their source domains through routing.
The engine rejects a direct crossing through an address, enable or data
net. Clock selection follows the physical site even when the cells appear
in a different order.

The previous placement pass could bind a LUT to a slot that reached
its destination RAM but was unreachable from the source RAM. The packer
now checks both ends for shared or combined RAM outputs. Identity LUTs
provide routing points on mixed-clock paths without adding registers.
The [one-to-two regression](../../../../../crates/weird-agrv2k/tests/fixtures/fabric/mixed-fan-123/top.v)
failed every placement attempt at seed 1 before the change. It now
routes on the first attempt with the same seed.

## Bench sequence

1. Load the fabric and Rust application into SRAM over Tigard DAP with
   UART TX held low. Confirm startup flag 0x50494e43. Sample IO14 on
   Logic Pro 8 D4 at 10 MS/s and 3.3 V.
2. The system clock fills 512 words in each forward bank. For the
   dual-input run, pulse [IO5](../ag32-pin-gate-2026-12-10/tigard-enable-control.cfg)
   512 times instead. The checker reads on that same clock.
3. Drive PIN21 from Tigard UART TX with 51,201 bytes of 0x55 at 12 Mbaud,
   8N1. A synchronous read and a delayed address let the copy engine
   write one transformed word per clock after the first read. It stops
   writing after address 511. For the gated run, send the same burst
   with IO5 low first and verify that reference activity continues.
4. With PIN21 stopped, capture the free-running system checker or pulse
   IO5 another 1,024 times. Score only the completed transfer. The test
   makes no assumption about simultaneous reads and writes to one address.

Each checker frame compares 512 parallel words over 1,024 clocks, then
adds eight reference increments. Bit 3 changes 65 times per correct
frame. A deliberately inverted expected bit in either return lane leaves
one transition per frame. The verifier checks every interval on the
free-running runs, allowing one 10 MS/s sample of quantization. For IO5
it checks a quiet fill and copy, 65 read transitions and the final long
marker interval. Host pacing does not establish an IO5 maximum frequency.

## Results

| Direct builds | Images | Result |
| --- | ---: | --- |
| One forward and one return bank | 1 | Repeated complete frames |
| Two forward and two return banks, system and PIN21 | 7 | All six choices of forward sites and a second pairing, including the gated case |
| Two forward and two return banks, IO5 and PIN21 | 1 | 65 transitions in one frame |
| One bank feeding two or three banks | 2 | Repeated complete frames |
| Two or three banks feeding one bank | 2 | Repeated complete frames |
| Invert one expected bit on either return lane | 2 | Reference only |

The normal CLI selected seed 4 for both builds. The plain run produced
1,397,801 transitions and the gated run produced 1,397,766 after enabling
IO5. With IO5 low, all 25,345 transitions followed the slower reference
cadence. Capture lengths vary with the running system clock. The verifier
checks the intervals rather than assuming a fixed host capture duration. Direct builds used seed 1. For the paired designs the site
digits alternate forward and return. In the fan designs the first digit
is the source, and in the fold designs the last digit is the destination.
Placement still matters. Trials at other site assignments encountered
routing congestion. The results cover these specific placements and rates.

| Board and boot mode | Rust | Embassy | Arduino | MicroPython | Weirdo and templates | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| Diretta v0, AGRV2KQ32, DAP SRAM | Experimental, blocking, hardware passed | Unchanged, unavailable here | Unchanged, unavailable here | Unchanged, unavailable here | Source CLI build and run, custom cores, unchanged templates | Reloaded wbig12, ten matching rounds |

## Reproduction

Run `python3 verify.py` here to check the manifest, original CSV digests,
transition sequences, placement, routing, physical selectors, CRCs and
[restored rounds](rounds.txt). Give the verifier an extracted
`bin/ag32-fabric` as its first argument to reproduce the images at the
recorded seeds and repeat the six [refusals](refusals.zip).
[projects.zip](projects.zip) holds the wrappers, constraints, requests,
images and logs, plus direct routes and CLI configurations. The CLI
projects use [main.rs](main.rs) with `executor = "none"`.
The [local Apple Silicon package](archive.sha256) reproduced all 17
hardware images and passed [63 archive builds](package.log). It has not
been published.
