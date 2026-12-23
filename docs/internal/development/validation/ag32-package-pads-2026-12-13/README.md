# Package pin locations in routed Supra designs

Supra 2026.03.b0 placed all 187 package pins in the four engine bond maps at
their recorded die coordinates. Each pin appeared once as an input and once
as an output. A third build per package changed only the constraints and
moved every port to a different pad of the same direction.

| Package | Mapped package pins | Input placements | Output placements | Reassigned placements |
| --- | ---: | ---: | ---: | ---: |
| Q32 | 26 | 26 | 26 | 26 |
| L48 | 34 | 34 | 34 | 34 |
| L64 | 49 | 49 | 49 | 49 |
| L100 | 78 | 78 | 78 | 78 |

The 561 comparisons check the physical package lead, final I/O cell X/Y/Z
and output-enable connection for that role. L100 has 78 entries in the table.
Its device metadata lists 79 user pins and the table has no entry for PIN_73.
[Four direct vendor controls](../ag32-pad-free-packages-2026-12-13/README.md#l100-pin-73)
show that Supra rejects PIN_73 in either direction and routes the port to PIN_77.

## Reproduce

In each case directory, run the following commands with the licensed Supra
2026.03.b0 tools on PATH. Replace AGRV2KL64 with the package for that case.

```sh
af --setup --design top --top_module top --device AGRV2KL64 --verilog top.v
cat pads.asf >> top.asf
yosys -c af_map.tcl top.v
af --batch --mode NATIVE --seed 666 -X 'set db_io_name_priority true'
```

Use a new working directory for each build. The raw batch log includes
provisional unassigned and virtual-pin messages during import. The verifier
uses the final routed Verilog. It follows each I/O cell's padio connection
back to its top-level port, checks the output enable, and compares coord_x,
coord_y and coord_z to the requested package pin in the engine database.
Each remap case reuses the first case's Verilog byte for byte and rotates
the physical lead assignments. All 187 coordinates followed those edits.

Run `python3 verify.py` here to check the retained images, constraints,
logs and routed netlists. These are vendor builds. They establish the
package-to-die pin mappings that the open engine uses. Silicon measurements
remain limited to the Diretta Q32. The [L64 and L100 source builds without user pins](../ag32-pad-free-packages-2026-12-13/README.md)
now have compiler coverage. The compiler also supports [four L48 left-edge outputs](../ag32-l48-left-outputs-2026-12-14/README.md).
The [top-edge output tests](../ag32-large-top-outputs-2026-12-14/README.md) subsequently checked two source-driven outputs on each larger package. The [full top-edge runs](../ag32-top-bank-2026-12-14/README.md) extend that coverage to 16 L64 and 24 L100 outputs. The [mixed-bank checks](../ag32-mixed-outputs-2026-12-14/README.md) add four left outputs on each of those targets. Physical measurements on the larger packages remain open.
