# Four split-clock RAMs on the Diretta Q32

Four independent 512 × 18 arrays can share a pair of read and write clocks.
The Diretta v0 passed both clock orders with PIN21 and the 10 MHz system
clock, and both orders with PIN21 and IO5. The system-clock version also
passed with IO5 acting as a registered enable for PIN21.

Use [the CLI configuration](../../firmware/ag32-toolchain/rust-toolchain.md)
with an engine reporting `pin_clock.max_split_arrays = 4`. Give every
array its own BEL from X13Y1_BRAM through X13Y4_BRAM. The
[complete example](../../../../../crates/weird-agrv2k/tests/fixtures/fabric/split-bank-good/top.v)
shows four writers on IO5 and readers on PIN21. The [later mixed-order profile](../ag32-mixed-ram-clocks-2026-12-17/README.md)
allows both directions together. All arrays in this record use
`ag32_split18`, the same clock order, full-word B writes and synchronous
A reads. For one clock on both ports use the
[common-clock profile](../ag32-pin-ram-banks-2026-12-17/README.md).

## Hardware results

Logic Pro 8 sampled IO14 on D4 at 10 MS/s and a 3.3 V threshold. Tigard
UART TX supplied 51,201 bytes of 0x55 at 12 Mbaud, 8N1, for a 6 MHz
PIN21 burst. The [IO5 control](../ag32-pin-gate-2026-12-10/tigard-enable-control.cfg)
supplied individual pulses or held the gate. The 10 MHz processor reached
0x50494e43 before releasing the PIN21 break. The numbers below count
transitions on the checker output. System reader capture lengths vary.

| Writer | Reader | Sites | Observed transitions |
| --- | --- | --- | ---: |
| IO5, 512 pulses | PIN21 | All four | 16,250 |
| IO5, wrong expected bit at Y3 | PIN21 | All four | 250 |
| PIN21 | IO5, 1,024 pulses | All four | 65 |
| System | PIN21 | All four | 16,250 |
| System | Gated PIN21 | All four | 0 disabled, 16,250 enabled |
| PIN21 | System | All four | 1,522,608 |
| Gated PIN21 | System | All four | 1,497,627 |
| System | PIN21 | Y1 and Y4 | 16,250 |
| PIN21 | System | Y2, Y3 and Y4 | 1,472,689 |

Both CLI builds with four system-clock writers produced 16,250 each.
The gated build stayed quiet with IO5 low. The CLI selected seeds 2 and 3
for the plain and gated builds. The nine direct builds used seed 1.

Each writer stops after 512 writes. Each bank permutes the address bits
and uses a different XOR mask. The checker compares all four outputs
against the delayed expected words. In each 1,024-clock frame it scores
512 simultaneous comparisons and adds eight reference increments. Bit 3
of this counter changes 65 times per successful frame. An inverted bit
in one bank leaves just the marker, once per frame. A stopped reader
produced zero transitions during writing.

The system reader runs continuously. The before and blocked captures
check its reference activity. An initial UART edge can write one word
on the ungated path. The scored captures begin after the writer stops.
The verifier checks the repeating intervals of 63 eight-cycle gaps,
136 cycles and 384 cycles to within one sample. It excludes the fill
interval, where same-address collisions between clocks are unspecified.
The IO5 test checks individual steps only. No IO5 frequency ceiling,
arbitrary clock crossings or mixed per-bank clock orders are qualified.

## Verification

Run `python3 verify.py` here to check the recorded hashes, image CRCs,
clock routes, both RAM selectors at every site, register clock domains,
Logic CSV digests and output sequences. Pass an extracted
`bin/ag32-fabric` to rebuild all 11 images and rerun the six refusals.
[projects.zip](projects.zip) contains the build inputs, images, logs and
direct routes. The CLI entries include the configuration and core for
a fresh Rust Diretta project using [main.rs](main.rs).
[refusals.zip](refusals.zip) covers mixed port orders, common and split
memories together, duplicate sites, and three clock crossings at Y3.

The [Apple Silicon development archive](archive.sha256) was built locally
and checked against [57 designs](package.log). It has not been published.
All board loads used SRAM. The [ten restored wbig12 rounds](rounds.txt)
match the earlier baseline.
