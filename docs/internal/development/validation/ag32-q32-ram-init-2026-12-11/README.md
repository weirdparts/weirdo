# Nonzero startup contents in Diretta Q32 block RAM

A writable 512 × 18 Port-A memory at X13Y4 returned every word from its
Verilog initializer on the first CPU reads after fabric configuration.
This uses the 8 MHz crystal, GCLK0 MCU bus, full-word writes and
the write-first core in [ram18.v](ram18.v). Board power stayed on.

## Recovering the bit order

At a 10 MHz MCU bus clock, the starting image, loader firmware, pin constraints and zero-initialized
design are in the [zero-initializer record](../ag32-zero-init-2026-12-11/README.md).
For each signature image we changed only the X13Y4 INIT_VAL selectors
in that image and recomputed its trailing CRC. Tigard loaded the image at
0x20002000 and the same firmware at 0x20000000. Command `r` returned all
512 words in address order. No memory write preceded the read.

Setting all 9,216 selectors produced 512 words of 0x3ffff. In signature
image *j*, selector *k* was set when bit *j* of *k + 1* was one. The
fourteen dumps identify the selector driving each memory bit. At address
*a*, lane *b* read selector *18a + b* for every address and lane. There
were no missing or repeated signatures. The board dumps are under `tags/`.
The verifier reconstructs the loaded images from the selector table and
checks their recorded SHA-256 hashes.

## Verilog to hardware

A seed-1 build of the same design with the address-dependent initializer
`18'h15555 ^ (i * 18'h135)` produced [fabric.bin](fabric.bin). It is
byte-identical to the image constructed independently from the measured
mapping, including the CRC. On three powered SRAM loads, all 512 first reads
matched the initializer. After each dump, command `p` wrote 0x20000 plus
the address into every word. A separate `r` returned all 512 replacements.
The last two loads therefore started with known, different prior contents.
The loader transcripts and complete UART dumps are retained here.

## Normal CLI

A fresh Rust build used the R2 CLI, the source-built engine and the R2
Yosys frontend. The project used the zero-initializer record's project
configuration, firmware source and [ram18.v](ram18.v) from this directory.
The ordinary four-seed build selected seed 1 and returned the same 99,944-byte
fabric image as the single-seed build. The CLI checked the 4,196-byte firmware
and loaded it using `weirdo run --no-monitor` with the rebuilt ELF.
Both 512-word dumps matched again. Each restoration of the original-cycle
wbig12 image passed ten rounds at 1,000 parallel steps per round.
Read-first and no-change variants each passed one additional build, SRAM
load and both full dumps through the CLI. Only the assignment to the BRAM
read register changed between the three Verilog variants. The recorded images
used different placements. Every image contains the same measured INIT bits.
These runs check startup and full-word writes. Collision-cycle behavior at
10 MHz was measured [separately](../ag32-read-policies-2026-12-10/README.md).

At 20 MHz, three more source-engine CLI builds passed timing and both
512-word dumps. The first read of every word matched the initializer in each
of the write-first, read-first and no-change variants. Each stored the full
replacement pattern on a subsequent write pass. See the corresponding
`cli/20-*` directories for the input, images, timing reports and captures.

A second firmware build for each 20 MHz design reused its exact fabric image.
On a fresh SRAM load, [the collision probe](collision.rs) first checked all 512
initial words. For each read-during-write test it set three distinct values:
the previous output, the old word at the write address and the incoming word.
It captured the read output from the write edge, then read the stored word
separately. Each policy passed 55,296 comparisons, including 13,824 write-edge
snapshots. Running the same sequence while expecting the next policy caused
all 13,824 snapshots to fail for each image. All other comparisons still
passed. The final wbig12 restore passed ten rounds.

| Configuration | Rust | C/C++ | Arduino | MicroPython | Project and loader |
| --- | --- | --- | --- | --- | --- |
| Diretta Q32, powered SRAM, initialized x18 Port A at 10 and 20 MHz | Hardware-passed | Unsupported AG32 adapter | Unsupported | Unsupported | R2 CLI and Yosys, source-built fabric engine, Tigard SRAM load |

To check the captures, run `python3 verify.py` in this directory from the
repository checkout. This experiment covers full-word initialization on
one site at these two clocks. Cold power-on, the output before the first read,
masked writes with an initializer, Port B and other rates are open.
