from pathlib import Path as _Path
_repo = _Path(__file__).resolve().parents[6]
import os as _os
_tools = _Path(_os.environ.get('WEIRDO_REPLAY_TOOLS', _repo.parent / '.tools'))

from pathlib import Path
import subprocess,shutil
root=_tools / 'agm';name='parity_clock_gate_phase';work=root/'work'/name
if work.exists():shutil.rmtree(work)
work.mkdir()
(work/'top.v').write_text('''module top(input PIN_21, output PIN_14, output PIN_7);
(* keep=1 *) reg phase=0;
always @(posedge PIN_21) phase<=~phase;
wire gated,clk;
(* keep=1 *) alta_gclkgen #(.ENA_REG_MODE(1'b0)) gate(.clkin(PIN_21),.ena(phase),.clkout(gated));
(* keep=1 *) alta_io_gclk clock_buffer(.inclk(gated),.outclk(clk));
reg [7:0] n=0;
always @(posedge clk) n<=n+1'b1;
assign PIN_14=n[0]; assign PIN_7=n[7];
endmodule
''')
(work/'pins.asf').write_text('set_instance_assignment -extension -name FIXED_COORD -to gate {22 4 0}\nset_instance_assignment -extension -name FIXED_COORD -to clock_buffer {22 4 0}\n')
command="af --setup --design top --top_module top --device AGRV2KQ32 --verilog top.v >setup.log 2>&1; cat pins.asf >> top.asf; yosys -c af_map.tcl top.v >map.log 2>&1; af --batch --mode NATIVE --seed 666 -X 'set db_io_name_priority true' >batch.log 2>&1"
with Path('/tmp/ag32-clock-parity/gate-phase.log').open('w')as log:r=subprocess.run([str(root/'supra-run.sh'),name,command],stdout=log,stderr=log)
assert r.returncode==0 and (work/'top.bin').exists()
assert 'Error:'not in(work/'batch.log').read_text()
print('Phase-controlled gate built')
