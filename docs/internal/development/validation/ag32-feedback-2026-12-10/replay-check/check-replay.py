from pathlib import Path
import json,subprocess,os,hashlib
root=Path('/tmp/ag32-placement-feedback');case=root/'paired-v6/candidate/wbig10n-seed3';work=root/'replay-check';work.mkdir(exist_ok=True)
meta=next(p for p in sorted((case/'replay').glob('*.meta.json')) if json.loads(p.read_text()).get('routing_feedback'))
state=json.loads(meta.read_text());assert state['routing_feedback']['eligible'] and state['routing_feedback']['unfinished']==0
before=meta.read_bytes();environment={k:v for k,v in os.environ.items() if not k.startswith(('AGRV2K_','NPR_','NEXTPNR_'))}
with (work/'pnr.log').open('w') as log:
 p=subprocess.run([str(root/'replay-pnr-v6'),'--meta',str(meta),'--write',str(work/'routed.json')],env=environment,stdout=log,stderr=log)
assert p.returncode==0,work/'pnr.log'
assert meta.read_bytes()==before
assert 'HeAP: weighting' in (work/'pnr.log').read_text()
environment.update(state['environment'])
with (work/'bitgen.log').open('w') as log:
 p=subprocess.run([str(root/'replay-bitgen-v6'),str(work/'routed.json'),str(work/'fabric.bin'),'--data',str(root/'data-v2')],env=environment,stdout=log,stderr=log)
assert p.returncode==0,work/'bitgen.log'
actual=hashlib.sha256((work/'fabric.bin').read_bytes()).hexdigest();expected=hashlib.sha256((case/'fabric.bin').read_bytes()).hexdigest();assert actual==expected,(actual,expected)
out={'meta':meta.name,'meta_sha256':hashlib.sha256(before).hexdigest(),'embedded_feedback_restored':True,'metadata_unchanged':True,'fabric_sha256':actual,'matches_accepted_image':True,'pnr_sha256':hashlib.sha256((root/'replay-pnr-v6').read_bytes()).hexdigest(),'bitgen_sha256':hashlib.sha256((root/'replay-bitgen-v6').read_bytes()).hexdigest()}
(work/'results.json').write_text(json.dumps(out,indent=2)+'\n');print(out,flush=True)
