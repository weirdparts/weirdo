#!/bin/bash
# Run in an extracted control directory with Supra mounted at /supra.
IFS=- read -r pkg mode slot seed <<< "${PWD##*/}"
set -e
export S=/supra/Supra-2026.03.b0
export LD_LIBRARY_PATH=$S/syslib:/usr/lib/x86_64-linux-gnu PATH=$S/bin:$S/map/bin:$PATH
af --setup --design top --top_module top --device AGRV2K${pkg} --verilog top.v >setup.log 2>&1
cat pads.asf >> top.asf
cp $S/map/share/agm/rodina/cells_map.v combo.v
sed -i "s/cycloneive_io_ibuf _TECHMAP_REPLACE_.*/alta_rio _TECHMAP_REPLACE_ (.padio(I), .combout(O), .datain(1'b0), .oe(1'b0));/;s/cycloneive_io_obuf _TECHMAP_REPLACE_ (.o(O), .i(I), .oe(1'b1));/alta_rio _TECHMAP_REPLACE_ (.padio(O), .datain(I), .oe(1'b1));/;s/cycloneive_io_obuf _TECHMAP_REPLACE_ (.o(O), .i(I), .oe(E));/alta_rio _TECHMAP_REPLACE_ (.padio(O), .datain(I), .oe(E));/" combo.v
sed -i '40,41c\   alta_rio _TECHMAP_REPLACE_ (.padio(IO), .combout(O), .datain(I), .oe(E));' combo.v
sed -i 's#+/agm/rodina/cells_map.v#combo.v#g' af_map.tcl
yosys -c af_map.tcl top.v >map.log 2>&1
af --batch --mode NATIVE --seed ${seed} -X 'set db_io_name_priority true' >batch.log 2>&1
