"""Recover all 81 corridor fields from the retained vendor image."""
import argparse,csv,json,sys
from pathlib import Path
here=Path(__file__).resolve().parent
parser=argparse.ArgumentParser(description=__doc__)
parser.add_argument('--data',type=Path,default=here.parents[5]/'crates/weird-agrv2k/data/chipdb')
parser.add_argument('--output',type=Path)
args=parser.parse_args()
raw=(here.parent/'buffer0/buffer0-raw.bin').read_bytes()[8:]
rows=list(csv.DictReader((args.data/'pips_full.csv').open()))
path=['X0Y1_InputMUX00','X1Y1_RMUX09','X1Y4_RMUX38','X5Y4_RMUX51','X9Y4_RMUX15','X13Y4_RMUX68','X17Y4_RMUX91','X21Y4_RMUX95','X21Y4_OMUX15','X22Y4_IOMUX00']
output=[]
for hop,(x,y,i) in enumerate([(1,1,9),(1,4,38),(5,4,51),(9,4,15),(13,4,68),(17,4,91),(21,4,95)]):
 block=10*(i%6);mux='CFG_RMUX'+str(i//6)
 group=sorted((int(r['sel']),int(r['byte']),int(r['mask'])) for r in rows if r['x']==str(x) and r['y']==str(y) and r['mux']==mux and block<=int(r['sel'])<block+10)
 assert len(group)==10 and sum(bool(raw[b]&m) for s,b,m in group)==2
 for s,b,m in group:output.append([path[hop],path[hop+1],b,m,int(bool(raw[b]&m))])
# This presentation has a one-bit enable even though its RRG cfg label is empty.
group=[r for r in rows if r['x']=='21' and r['y']=='4' and r['mux']=='CFG_OMUX15']
assert len(group)==1
b,m=int(group[0]['byte']),int(group[0]['mask'])
output.append([path[7],path[8],b,m,int(bool(raw[b]&m))])
rootmap=json.loads((here/'root-mapping.json').read_text())
for i in range(10):
 b,m=rootmap[f'CFG_IOMUX0<{i}>'];output.append([path[8],path[9],b,m,int(bool(raw[b]&m))])
assert len(output)==81
f=args.output.open('w',newline='') if args.output else sys.stdout
writer=csv.writer(f,lineterminator='\n');writer.writerow(['source','destination','byte','mask','value']);writer.writerows(output)
if args.output:f.close()
