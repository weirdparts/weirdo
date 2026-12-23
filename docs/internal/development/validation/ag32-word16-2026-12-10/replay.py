from pathlib import Path as _Path
_repo = _Path(__file__).resolve().parents[5]
_home = _Path.home()

from pathlib import Path
import json,shutil,subprocess,hashlib,os
root=Path('/tmp/ag32-word16');repo=_repo;out={}
for tag,seed in [('cpu',4),('cycle',2),('cpu20',4),('cycle20',2)]:
 fabric,=(root/tag/'target/weirdo/prototype').glob('fabric-*/fabric.bin');src=fabric.parent;work=root/(tag+'-replay');work.mkdir(exist_ok=True)
 if not (work/'capture').exists():
  for n in ['top.v','board.pcf']:shutil.copyfile(src/n,work/n)
  req=json.loads((src/'request.json').read_text());req['directory']=str(work);req['seed_waves']=[[seed]];(work/'request.json').write_text(json.dumps(req,indent=2)+'\n')
  env=dict(os.environ,AG32_FABRIC_REPLAY_DIR=str(work/'capture'),AG32_FABRIC_YOSYS=str(_home) + '/.weirdo/toolchains/2026.12.10-r1/aarch64-apple-darwin/ag32-fabric/bin/ag32-fabric')
  with (root/(tag+'-replay.log')).open('w') as log:
   subprocess.run(['/tmp/ag32-auto-place/target/release/ag32-fabric','build',str(work/'request.json'),'--data',str(repo/'crates/weird-agrv2k/data')],env=env,stdout=log,stderr=log,check=True)
 expected=hashlib.sha256(fabric.read_bytes()).hexdigest();assert hashlib.sha256((work/'fabric.bin').read_bytes()).hexdigest()==expected,tag
 netlist=sorted(p for p in (work/'capture').glob('*.json') if not p.name.endswith('.meta.json'))[-1];m=json.loads(netlist.read_text())['modules']['top'];ram,=[c for c in m['cells'].values() if c['type']=='ALTA_BRAM9K']
 assert ram['parameters']['PORTA_WIDTH']=='00000';q=m['netnames']['core_ram.q']['bits'];assert len(q)==16 and len(set(q))==16 and q==ram['connections']['DataOutA'][:16]
 live={bit for bit in ram['connections']['DataInA'] if isinstance(bit,int)}
 out[tag]={'seed':seed,'fabric_sha256':expected,'physical_mode':'x18','logical_width':16,'live_output_bits':len(q),'distinct_input_bits':len(live),'parameters':{k:v for k,v in ram['parameters'].items() if k!='INIT_VAL'},'attributes':ram['attributes'],'connections':ram['connections'],'clock_mhz':json.loads((src/'request.json').read_text())['sysclk_mhz']}
 print(tag,expected,'one x18 block, sixteen live output bits',flush=True)
(root/'mapped-memory.json').write_text(json.dumps(out,indent=2)+'\n')
