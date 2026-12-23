from pathlib import Path as _Path
_repo = _Path(__file__).resolve().parents[5]
_home = _Path.home()

from pathlib import Path
import subprocess,json,sys
root=Path('/tmp/ag32-ram-policy/formal');root.mkdir(exist_ok=True)
engine=_home / '.weirdo/toolchains/2026.12.10-r1/aarch64-apple-darwin/ag32-fabric/bin/ag32-fabric'
mapfile=Path(sys.argv[1]) if len(sys.argv)>1 else _repo / 'crates/weird-agrv2k/data/synth/ag32_brams_map.v'
model='''module ALTA_BRAM9K #(parameter INIT_VAL=0,PORTA_WIDTH=0,PORTB_WIDTH=0,CLKMODE=0,PORTB_CLKIN_EN=1,PORTB_CLKOUT_EN=1)
(input [12:0] AddressA,AddressB,input [17:0] DataInA,DataInB,output reg [17:0] DataOutA,DataOutB,
 input WeA,WeB,ReA,ReB,input [1:0] ByteEnA,ByteEnB,input Clk0,Clk1,ClkEn0,ClkEn1);
reg [17:0] mem[0:3];integer i;initial begin DataOutA=0;DataOutB=0;for(i=0;i<4;i=i+1) mem[i]=0;end
always @(posedge Clk0) if(ClkEn0) begin DataOutA<=mem[AddressA[5:4]];if(WeA) mem[AddressA[5:4]]<=DataInA;end
always @(posedge Clk1) if(ClkEn1) begin DataOutB<=mem[AddressB[5:4]];if(WeB) mem[AddressB[5:4]]<=DataInB;end
endmodule
'''
(root/'native-old-model.v').write_text(model)
results=[]
for port in ['A','B']:
 for mode in ['OLD','NEW','NO_CHANGE']:
  text='''module top(input clk,ce,we,input [1:0] address,input [17:0] data,output ok);
reg [17:0] reference[0:3];reg [17:0] expected=0;integer i;
initial for(i=0;i<4;i=i+1) reference[i]=0;
always @(posedge clk) if(ce) begin
 if(we) reference[address]<=data;
 REF_READ
end
wire [17:0] out;
\\$__ALTA_BRAM9K_ #(.PORT_A_WIDTH(18),.PORT_B_WIDTH(18),.PORT_A_OPTION_WRITEMODE("MODE_A"),.PORT_B_OPTION_WRITEMODE("MODE_B")) dut (
 .PORT_A_CLK(clk),.PORT_A_CLK_EN(CE_A),.PORT_A_ADDR(ADDR_A),.PORT_A_WR_DATA(DATA_A),.PORT_A_WR_EN(WE_A),.PORT_A_RD_DATA(OUT_A),
 .PORT_B_CLK(clk),.PORT_B_CLK_EN(CE_B),.PORT_B_ADDR(ADDR_B),.PORT_B_WR_DATA(DATA_B),.PORT_B_WR_EN(WE_B),.PORT_B_RD_DATA(OUT_B));
assign ok=(out==expected);
endmodule
'''
  read={'OLD':'expected<=reference[address];','NEW':'if(we) expected<=data;else expected<=reference[address];','NO_CHANGE':'if(!we) expected<=reference[address];'}[mode]
  text=text.replace('REF_READ',read)
  for p in ['A','B']:
   live=p==port
   for key,value in [('MODE',mode if live else 'OLD'),('CE','ce' if live else "1'b0"),('ADDR',"{7'b0,address,4'b1111}" if live else "13'b0"),('DATA','data' if live else "18'b0"),('WE','we' if live else "1'b0"),('OUT','out' if live else '')]:text=text.replace(key+'_'+p,value)
  source=root/(port+'-'+mode+'.v');source.write_text(text)
  command=f'read_verilog -sv {root}/native-old-model.v {source}; chtype -set $__ALTA_BRAM9K_ top/dut; techmap -autoproc -map {mapfile}; hierarchy -check -top top; proc; flatten; memory; opt; sat -seq 8 -prove ok 1 -verify -set-init-zero'
  with (root/(port+'-'+mode+'.log')).open('w') as log:p=subprocess.run([str(engine),'yosys','-Q','-T','-p',command],stdout=log,stderr=log)
  results.append({'port':port,'mode':mode,'steps':8,'passed':p.returncode==0})
  print(results[-1],flush=True)
(root/'results.json').write_text(json.dumps({'native_model':'read-first, zero-initialized 4-word reduction; positive edge and active-high clock enable; no cross-port collision claim','map':str(mapfile),'cases':results},indent=2)+'\n')
assert all(r['passed'] for r in results)
