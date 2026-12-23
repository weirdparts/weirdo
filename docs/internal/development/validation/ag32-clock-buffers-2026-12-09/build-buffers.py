from pathlib import Path as _Path
_repo = _Path(__file__).resolve().parents[5]
import os as _os
_tools = _Path(_os.environ.get('WEIRDO_REPLAY_TOOLS', _repo.parent / '.tools'))

from pathlib import Path
import subprocess, concurrent.futures, shutil
root=_tools / 'agm'
def build(index):
    name=f'parity_clock_buffer{index}'
    work=root/'work'/name
    if work.exists(): shutil.rmtree(work)
    work.mkdir()
    (work/'top.v').write_text('''module top(input PIN_21, output PIN_14, output PIN_7);
wire clk;
(* keep = 1 *) alta_io_gclk clock_buffer(.inclk(PIN_21), .outclk(clk));
reg [7:0] n=0;
always @(posedge clk) n<=n+1'b1;
assign PIN_14=n[0]; assign PIN_7=n[7];
endmodule
''')
    (work/'pins.asf').write_text(f'set_instance_assignment -extension -name FIXED_COORD -to clock_buffer {{22 4 {index}}}\n')
    command="af --setup --design top --top_module top --device AGRV2KQ32 --verilog top.v >setup.log 2>&1; cat pins.asf >> top.asf; yosys -c af_map.tcl top.v >map.log 2>&1; af --batch --mode NATIVE --seed 666 -X 'set db_io_name_priority true' >batch.log 2>&1"
    with Path(f'/tmp/ag32-clock-parity/buffer{index}.log').open('w')as log:
        result=subprocess.run([str(root/'supra-run.sh'),name,command],stdout=log,stderr=log)
    if index==5:
        assert not (work/'top.bin').exists(),name
        print(name,'rejected input route',flush=True)
        return
    assert result.returncode==0 and (work/'top.bin').exists(),name
    assert 'Error:' not in (work/'batch.log').read_text(),name
    print(name, 'built', flush=True)
with concurrent.futures.ThreadPoolExecutor(max_workers=3)as pool:
    list(pool.map(build,range(6)))
