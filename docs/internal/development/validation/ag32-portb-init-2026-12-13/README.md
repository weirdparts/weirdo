# First masked write through Port B

At X13Y4 on Diretta Q32, a first write through Port B preserves the initialized
nine bits in each disabled lane. Port A reads a separate registered address.
Both ports use the same rising edge of the 10 or 20 MHz MCU bus clock with HSE8.
The native primitive accepts a fully specified INIT_VAL. Ordinary Verilog
uses a 512-word initializer on an array with the ag32_sdp18_masked style.

Each run starts with a powered SRAM load. Before the first memory write,
the CPU reads all 512 words. It then sends the complement of the initialized
value through Port B, using a different mask at each address, and reads the
whole bank through Port A. Before the next reload it writes and verifies a
third pattern. Four rotations make each mask the first write at every address.

The retained Verilog, project settings, firmware, fabric images and UART rows
identify each run. The verifier checks all 9,216 encoded initializer bits
against the requested words and checks every readback. Exchanging the expected
lane order gives 256 wrong words per rotation of the nonzero initializer.
The zero-initialized control uses the same packaged compiler and firmware.
Each design also runs 55,296 lane-write comparisons after startup.

Run `python3 verify.py` here. The source builds cover native and inferred
RTL at both clock rates. The local Apple Silicon package builds the two 20 MHz
inferred controls. Both groups end with ten verified rounds of 1,000 parallel
wbig12 updates. The fixture sdpmaskinit18 records the inferred 20 MHz image.

The packer checks registered data, addresses and write controls. Imported
routed netlists are checked again at bit generation. The refusal cases cover
direct MCU inputs, a partially defined nonzero initializer, 40 MHz and another
site. This record covers powered SRAM configuration with Rust and no executor.
Cold power-on and other packages need separate measurements. The AG32 C/C++,
Embassy, Arduino and MicroPython adapters remain unsupported for this test.

## Same-address read on the first write

Sixteen additional powered SRAM loads used the local Apple Silicon package,
native and inferred RAM at both rates, and four mask rotations per build.
Before each address's first write, the CPU reads a different address. It then
captures Port A on the edge that writes Port B to the same address, and reads
the updated word later. The UART rows contain all three values for each address.

All 8,192 edge captures returned the full initialized word. All 8,192 later
reads returned the merged word. Predicting the merged word on the write edge
would fail at 6,144 addresses across the sixteen loads. The other 2,048 used
mask 00, which preserves the entire word. The bench then restored the original
wbig12 image and checked ten rounds of 1,000 updates. The firmware source is
in `first-write.rs`, and each build has its fabric, firmware and UART captures.
