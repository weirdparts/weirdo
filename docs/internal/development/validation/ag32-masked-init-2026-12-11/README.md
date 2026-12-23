# First masked writes to initialized block RAM on Diretta Q32

On powered SRAM loads, a registered 512 × 18 Port-A array at X13Y4 retained
the initialized value of every disabled nine-bit lane on the first write.
The inferred Verilog array and the explicit ALTA_BRAM9K primitive both passed
at 10 and 20 MHz using the 8 MHz board crystal and MCU bus clock.

## First-write test

The CPU read all 512 addresses before writing RAM. It then issued one
write per address, supplying the complement of the initialized word so that
any erroneous lane enable changed the observed value. The two middle masks
distinguish the low and high lanes. Mask 00 tests preservation of both,
and mask 11 tests replacement of both.

After each write sweep the CPU read every address, then filled the complete
array with `0x20000 + address` and verified that fill. The next fabric reload
had to restore its initializer over these known contents. Four reloads of
each nonzero design rotated the mask by address so that each address saw
each possible mask as its first write on one load. The zero-initialized
controls at 20 MHz used the same incoming data and ran one rotation each.

| Build | Frequency | First-write sweeps | Additional masked comparisons |
| --- | --- | ---: | ---: |
| Inferred with nonzero pattern | 10 and 20 MHz | 4 per rate | 55,296 per rate |
| Native with nonzero pattern | 10 and 20 MHz | 4 per rate | 55,296 per rate |
| Inferred and native with explicit zero | 20 MHz | 1 per design | 55,296 per design |
| Inferred with nonzero pattern, local macOS archive | 20 MHz | 4 | 55,296 |

The additional comparisons use nine walking address bits, eighteen walking
data bits and all four lane masks after full writes. Both the write interface
and the readout registers follow the [registered masked RAM design](../ag32-masked-ram-2026-12-10/README.md).
The firmware selects the address and issues a settling bus transaction before
each read. Address-register and settling transactions cannot write the RAM.

## Compiler and package

The packer accepts a fully known 9,216-bit initializer on the registered x18
profile. It also retains the existing treatment of unspecified and zero
initial contents. Bit generation checks the actual routed register clocks
and the LUT inputs that can influence each write control. Routed snapshots
therefore receive their own check of the register staging. The released R2 engine rejected the
nonzero initializer. The new engine rejected both the direct MCU data input
and the 40 MHz masked profile in separate control builds.

The R2 CLI built and loaded each project. Six builds used the source engine
and R2's Yosys frontend. A seventh used the local Apple Silicon package,
including its bundled Yosys, via `WEIRDO_AG32_FABRIC`. The local package
is identified by SHA-256 in `local-package.json`. Downloaded R2 keeps its
previous masked-RAM support. The archive test synthesizes the new 20 MHz
fixture with seed 1 and checks its image digest against the hardware run.

## Evidence

Run `python3 verify.py` in this directory from the repository checkout.
Each case includes its RTL, CLI build request and logs, firmware payload,
fabric image, and raw UART records in chronological order. Each rotation
contains three dumps in startup, masked-write and full-overwrite order.
The last line is the stress-test result. The verifier reads the X13Y4 INIT
selectors directly from each image, compares every word and checks the
artifact digests. As a control, decoding the nonzero masked-write captures
with the two enables swapped gives exactly 256 mismatches per rotation.
The [initializer mapping](../ag32-q32-ram-init-2026-12-11/README.md)
was measured independently.

Both source and archive runs ended by restoring original-cycle wbig12. Both
restores passed ten rounds of 1,000 parallel steps. Qualification covers
powered SRAM reconfiguration on Diretta, one site and one clock domain.
Cold power-on, Port B, cross-port collisions and other frequencies remain open.

| Configuration | Rust | C/C++ | Arduino | MicroPython | Upload and recovery |
| --- | --- | --- | --- | --- | --- |
| Diretta Q32, registered masked Port A, 10 and 20 MHz | Hardware-passed | Unsupported AG32 adapter | Unsupported | Unsupported | R2 CLI, Tigard SRAM load, wbig12 restored |
