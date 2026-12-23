# Zero-initialized writable RAM on Diretta Q32

With the released R2 CLI, an explicit Verilog loop initializing all 512 words
to zero produced zero on the first CPU read of every word after SRAM fabric
configuration. The probe uses the write-first x18 Port-A arrangement at X13Y4,
HSE 8 MHz and a 10 MHz fabric clock. The CPU sets the read address through
register 0 and reads the data through register 1. It writes no memory before
the initial dump.

Three consecutive loads of the same firmware and fabric image passed. After
each initial dump, the CPU wrote 0x20000 plus the address into every word and
read them all back. This gave 1,536 zero-value comparisons and 1,536 distinct
nonzero readback comparisons. The second and third loads followed verified
nonzero contents. Each UART file contains one complete dump in address order.

This checks SRAM reconfiguration, with board power applied throughout. Cold
power-on, arbitrary initializer values, the initial output register before
the first read, other ports and other clock rates still need qualification.
A second build changed only the RTL initializer to an address-dependent
pattern and used seed 1. Placement and timing passed. Bit generation refused
the initialized Port-A profile. The refusal log is retained in `pattern`.

The test used the normal managed Rust SRAM project and Tigard. It changes no
runtime, template or recovery support. The board was restored to the qualified
R2 wbig12 workload and passed ten rounds of 1,000 parallel steps each.
Run `python3 verify.py` to verify every word, restore round and artifact hash.
