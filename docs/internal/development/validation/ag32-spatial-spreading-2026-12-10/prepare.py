from pathlib import Path as _Path
_repo = _Path(__file__).resolve().parents[5]

import collections,gzip,hashlib,json,os,pathlib,re,subprocess
repo=_repo
work=pathlib.Path('/tmp/ag32-spatial-place')
source=repo/'docs/internal/development/validation/ag32-feedback-2026-12-10/candidate/wbig10n-seed7/replay'
original=json.loads((source/'seed7-run1-attempt01.meta.json').read_text())
feedback=json.loads((source/'seed7-run1-attempt02.meta.json').read_text())['routing_feedback']
text=gzip.decompress((source/'seed7-run1-attempt01.log.gz').read_bytes()).decode()
tiles=collections.Counter()
for x,y,resource,nets in re.findall(r'^  X(\d+)Y(\d+)_([^:]+): (.+)$',text,re.M):
 tiles[int(x),int(y)]+=len(nets.split(', '))-1
assert sum(tiles.values())==feedback['overuse']==371
feedback['tile_overuse']=[[x,y,n] for (x,y),n in sorted(tiles.items())]
clean={k:v for k,v in os.environ.items() if not k.startswith(('AGRV2K_','NPR_','NEXTPNR_'))}
env=dict(clean,**original['environment'])
env['AGRV2K_DATA']=str(repo/'crates/weird-agrv2k/data/chipdb')
env['AGRV2K_SPECIAL_ROUTE_DEVDB']=str(work/'devdb')
env['AGRV2K_NATIVE_ENABLE_INFEASIBLE_REPORT']=str(work/'native-enable.json')
flags=['AGRV2K_CONDUCTION_GATE=1','AGRV2K_HW_CARRY=1','AGRV2K_LEDPADS=1','AGRV2K_STRICT_GATE=1','AGRV2K_XBAR_CONDUCT=1','AGRV2K_CLEAN_SEL_GATE=1','AGRV2K_PHYSICAL_IO=1','AGRV2K_PADFEED_TOP=1','AGRV2K_HARDEN_PADFEED=1','AGRV2K_LEFT_PAD_OUT=1']
cmd=[str(work/'baseline/agrv2k-emit'),'--data',str(repo/'crates/weird-agrv2k/data'),'--out',str(work/'devdb'),'--manifest','--native-enable']
for f in flags:cmd.extend(['--env',f])
with (work/'emit.log').open('w') as log:subprocess.run(cmd,env=env,stdout=log,stderr=log,check=True)
for tag,spread in [('control','0'),('spatial','1')]:
 dest=work/tag;dest.mkdir(exist_ok=True)
 state=json.loads(json.dumps(original))
 state['command']=[('chipdb='+str(work/'devdb')) if x.startswith('chipdb=') else x for x in state['command']]
 state['environment']={k:v for k,v in env.items() if k.startswith('AGRV2K_')}
 state['environment']['AGRV2K_ROUTING_SPREAD']=spread
 state['routing_feedback']=feedback
 (dest/'attempt.meta.json').write_text(json.dumps(state,indent=2)+'\n')
 (dest/'attempt.json').write_bytes(gzip.decompress((source/'seed7-run1-attempt01.json.gz').read_bytes()))
(work/'feedback-provenance.json').write_text(json.dumps({'overuse':371,'tiles':len(tiles),'method':'Sum distinct net owners minus one per physical wire in the retained complete overuse report; total equals the captured router feedback','source_log':str(source/'seed7-run1-attempt01.log.gz'),'source_log_sha256':hashlib.sha256((source/'seed7-run1-attempt01.log.gz').read_bytes()).hexdigest()},indent=2)+'\n')
with (work/'control/pnr.log').open('w') as log:
 p=subprocess.run([str(work/'baseline/agrv2k-pnr'),'--meta',str(work/'control/attempt.meta.json'),'--write',str(work/'control/routed.json')],env=clean,stdout=log,stderr=log)
(work/'control/returncode.json').write_text(json.dumps({'returncode':p.returncode})+'\n')
print('control return code',p.returncode,flush=True)
