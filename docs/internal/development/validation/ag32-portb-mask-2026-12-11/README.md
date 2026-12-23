# Nine-bit write enables on Port B

A 512 × 18 X13Y4 memory on Diretta Q32 can write either nine-bit lane on Port B
while Port A reads an independent address. Both ports use the 10 or 20 MHz
MCU bus clock. A same-address read on the B write edge returns the old full
word for all four masks. The next read shows the enabled lanes updated and
the disabled lanes preserved.

## What was measured

The CPU filled every word with `0x20000 + address`, then issued one masked
update per address with data `~(0x15555 ^ (address * 0x135))`. Four rotations
of the mask ensured every address received all four masks. Each `lanes-*.uart`
is the resulting full 512-word dump. A separate stress test walked the nine
address bits and eighteen data bits. It changed every input bit for each
mask so that a wrong lane enable was observable.

| CLI build | Rates | Full-array checks per run | Same-address snapshots per run |
| --- | --- | ---: | ---: |
| Native and inferred independent address probes | 10, 20 MHz | 55,296 plus 2,048 dumped words | Separate probe |
| Native and inferred collision probes | 10, 20 MHz | 55,296 plus 2,048 dumped words | 55,296 |
| Inferred collision probe, bundled Apple Silicon archive | 10, 20 MHz | 55,296 plus 2,048 dumped words | 55,296 |
| Native control with the two physical enables exchanged | 20 MHz | 27,648 of 55,296 deliberately wrong | Separate probe |

For the collision test, the CPU primes Port A with a different address and
a value distinct from both the old word at the destination and the incoming
data. The probe presents the destination to A and B on the same rising edge
and captures A's synchronous output. It then releases capture and reads the
stored word. The three error counters in `collision.uart` count wrong
previous words, wrong snapshots and wrong stored words. All three stayed
zero in every positive run. The lane control passed full writes and disabled
writes, and detected every swapped single-lane write.

## Compiler and reproduction

The `ag32_sdp18_masked` style maps the two nine-bit lane enables to physical
ByteEnB. The packer checks registered read and write addresses, write data
and write controls on the same clock. The retained negative builds apply
direct MCU data to each address, data, mask or strobe input, select 40 MHz
or provide nonzero startup data. Each fails packing.

Run `python3 verify.py` in this directory to check the captures and their
digests. The fixed-seed 20 MHz fixture reproduces the board-tested inferred
image from Verilog. `local-package.json` identifies the locally built archive
and `archive-smoke.log` records resynthesis of the packaged RAM profiles.
The R2 CLI used Tigard for powered SRAM loads. Each group restored wbig12 and
checked ten rounds of 1,000 parallel updates. `lanes.rs` supplies the
full-array tests. `collisions.rs` adds the same-address test.

This qualification starts after the CPU has filled each address. Startup
contents for masked Port B, unrelated clocks, additional physical sites and
other frequencies have separate qualification needs. The board tests use
Rust without an executor. AG32 C/C++, Embassy, Arduino and MicroPython
adapters remain unsupported for this workload.
