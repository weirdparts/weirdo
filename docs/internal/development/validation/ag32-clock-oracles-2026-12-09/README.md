# Pin and gated clock vendor witnesses

These vendor oracle builds identify candidate clock routes. The UART-pin counter
also passed the limited Q32 hardware check below. Source-engine support remains
unavailable; the normal engine refuses these clock topologies.

A native Q32 counter with clock input on PIN_14 and output on PIN_7 routes its
input through fabric into X22Y4 IOMUX06, GclkDMUX03 and alta_gclkgen03. The
global route feeds X13Y0 BufMUX03 and a tile seam/clock selector. The decoded
route and active feature bits are retained. The plain counter build emits two
initial pin-location errors before its later ASF applies the requested pins;
its routed netlist confirms the final coordinates. Treat it as a routing lead.

The second pair names top-level ports PIN_14, PIN_18 and PIN_7 directly. Both
builds finish with zero errors and three warnings about automatically created
clock constraints. PIN_18 controls an explicit alta_gclkgen enable. The two
sources differ only in ENA_REG_MODE, zero versus one. Both routed netlists
preserve that parameter and place the gate and clock buffer at X22Y4 site 3.
Their complete binary images are nevertheless identical. This parameter alone
has not isolated an encoding change, so it does not qualify registered gating.

The feature map identifies CFG_ENA_REG_MODE[3] at raw byte 68258 mask 0x10,
but this is a map entry, not a successful differential or silicon witness for
its behavior. The input mux bits also need admission and ownership alongside
routing. The current clock validator binds one GCLK0 source catalog and its
active leaves. Extra sources require a separate topology, per-source leaf
ownership, timing constraints and hardware checks before normal builds may emit
them. The gate0/gate1 images have not been loaded onto the board.

Recreate each source with the local Supra native flow, device AGRV2KQ32 and
seed 666. The generated vendor executables and libraries are not redistributed.
The logs, source and routed netlists identify the experiment; the manifest
records image digests. Package/electrical coverage remains limited to Diretta
Q32 and the available Logic Pro and Nordic power analyzer.

## UART pin clock on the available board

The existing Tigard UART TX connection drives PIN_21, and Logic Pro channel 4
observes PIN_14. A vendor-built eight-bit counter takes PIN_21 as its clock and
exports bit 0 on PIN_14. Bit 7 on PIN_7 retains the full counter. Its routed
netlist traverses IOTILE(22,4) IOMUX00, GclkDMUX00 and global buffer 0 before
the tile clock mux. The separate PIN_14 oracle uses buffer 3.
The native Q32 build has zero errors and three automatic-clock warnings.

The SRAM diagnostic loaded raw image
`8942cf3563fb0058fc5cf61ae17a10fffa30e3b03f7c24eeb3c524031829c9bb`
with a 532-byte program while leaving the processor on its RC clock. The loader
stages the 99,944-byte fabric image and firmware in the same reset sequence.
A separate staging upload followed by a normal run cleared the staging area;
only `pin-clock-load2.log` records the successful load. No persistent image or
HAL/startup source changed. This probe cannot provide the normal fabric console.

Logic Pro sampled channel 4 at 10 MS/s with the 3.3 V logic setting. The seven captures
contain 8,840 transitions, exactly matching UART rising edges: 1,600 for 320
bytes of 0x55, 1,280 for 0xaa, 320 each for 0x00 and 0xff at 115,200 baud; 320
for 64 bytes of 0x55 at 9,600 baud; 5,000 for 1,000 bytes at 1 Mbaud; zero
while idle. Raw CSVs, results, sources, routed netlist, loader and image digests
are in `uart-pin-clock/`. Run `python3 check-captures.py` there to check the
saved captures without hardware.

This proves the counter's pin-clock route under these stimulus conditions on
this Q32 board. It does not qualify gated clocks, other packages, input jitter,
analog signal quality, voltage/temperature corners or a source-engine clock
implementation. No fast oscilloscope or L48/L64/L100 board is available. The
Nordic power analyzer was not needed for this digital clock check.

The subsequent [buffer and gate record](../ag32-clock-buffers-2026-12-09/README.md)
adds five physical buffer checks and a separate functional witness for the
registered mode bit on gate 0. It does not turn the identical original gate
parameter binaries into a successful differential. Bounded PIN21 source admission
and the [normal source CLI clock path](../ag32-pin-clock-cli-2026-12-09/README.md)
now pass hardware checks. Managed release packaging and general gated/multiple
clock-domain support remain in progress.
