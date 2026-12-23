from pathlib import Path as _Path
_repo = _Path(__file__).resolve().parents[5]
import os as _os
_tools = _Path(_os.environ.get('WEIRDO_REPLAY_TOOLS', _repo.parent / '.tools'))

from pathlib import Path
import subprocess,os,json,concurrent.futures
root=str(_repo)
def build(case):
 name,target,yosys,glibc=case
 env=dict(os.environ,YOSYS_DIR='/tmp/ag32-next/'+yosys,CARGO_TARGET_DIR=str(_tools) + '/weirdo-place/target')
 if glibc:env['GLIBC']=glibc
 with open('/tmp/ag32-parity-1209/r2-package-'+name+'.log','w') as log:
  r=subprocess.run(['sh','scripts/package-ag32-fabric.sh',target,'/tmp/ag32-parity-1209/dist-timing-r2'],cwd=root,env=env,stdout=log,stderr=log,check=True)
 print(name,r.returncode,flush=True)
with concurrent.futures.ThreadPoolExecutor(max_workers=2) as p:list(p.map(build,json.loads(Path('/tmp/ag32-parity-1209/package-jobs.json').read_text())))
