from pathlib import Path as _Path
_repo = _Path(__file__).resolve().parents[5]

import pathlib,gzip,json,subprocess,os,hashlib,time
repo=_repo;root=pathlib.Path('/tmp/ag32-spatial-place');work=root/'wbig12';work.mkdir(exist_ok=True)
source=repo/'docs/internal/development/validation/ag32-feedback-2026-12-10/candidate/wbig12-qualified-seed3/replay'
state=json.loads((source/'seed3-run1-attempt01.meta.json').read_text())
state['command']=[('chipdb='+str(root/'devdb')) if x.startswith('chipdb=') else x for x in state['command']]
state['environment'].update(AGRV2K_DATA=str(repo/'crates/weird-agrv2k/data/chipdb'),AGRV2K_SPECIAL_ROUTE_DEVDB=str(root/'devdb'),AGRV2K_NATIVE_ENABLE_INFEASIBLE_REPORT=str(work/'native-enable.json'))
(work/'attempt.meta.json').write_text(json.dumps(state,indent=2)+'\n')
(work/'attempt.json').write_bytes(gzip.decompress((source/'seed3-run1-attempt01.json.gz').read_bytes()))
env={k:v for k,v in os.environ.items() if not k.startswith(('AGRV2K_','NPR_','NEXTPNR_'))}
start=time.monotonic()
with (work/'pnr.log').open('w') as log:p=subprocess.run(['/tmp/ag32-auto-place/target/release/agrv2k-pnr','--meta',str(work/'attempt.meta.json'),'--write',str(work/'routed.json')],env=env,stdout=log,stderr=log)
assert p.returncode==0,work/'pnr.log'
env.update(state['environment'])
with (work/'bitgen.log').open('w') as log:p=subprocess.run(['/tmp/ag32-auto-place/target/release/agrv2k-bitgen',str(work/'routed.json'),str(work/'fabric.bin'),'--data',str(repo/'crates/weird-agrv2k/data')],env=env,stdout=log,stderr=log)
assert p.returncode==0,work/'bitgen.log'
digest=hashlib.sha256((work/'fabric.bin').read_bytes()).hexdigest();assert digest=='52363c2eca47f36c84e64c40223fb3c0fdadbafa5d7e22f41e3a01862ce4a3ff',digest
(work/'results.json').write_text(json.dumps({'fabric_sha256':digest,'matches_qualified_image':True,'seconds':round(time.monotonic()-start,3)},indent=2)+'\n')
print(digest,flush=True)
