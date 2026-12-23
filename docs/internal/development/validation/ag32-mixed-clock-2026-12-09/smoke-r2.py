from pathlib import Path as _Path
_repo = _Path(__file__).resolve().parents[5]
import os as _os
_tools = _Path(_os.environ.get('WEIRDO_REPLAY_TOOLS', _repo.parent / '.tools'))

from pathlib import Path
import os,tarfile,json,hashlib,subprocess,concurrent.futures,shutil,sys
s=Path('/tmp/ag32-parity-1209'); source=Path('/private/tmp/ag32-parity-1209/timing-multi/target/weirdo/prototype/fabric-afa6a180496eec89')
hosts=['aarch64-apple-darwin','x86_64-apple-darwin','x86_64-unknown-linux-gnu','aarch64-unknown-linux-gnu']
if len(sys.argv)>1:hosts=sys.argv[1:]
def check(host):
 work=_tools / 'ag32-package-smoke-r2-1209'/host; work.mkdir(parents=True,exist_ok=True)
 with tarfile.open(s/'dist-timing-r2'/('ag32-fabric-2026.12.09-r2-'+host+'.tar.xz')) as t:t.extractall(work,filter='data')
 engine=work/('ag32-fabric-2026.12.09-r2-'+host)
 for f in ['top.v','board.pcf']:shutil.copy(source/f,work/f)
 req=json.loads((source/'request.json').read_text()); req['directory']=str(work) if 'darwin' in host else '/work'; req['seed_waves']=[[3]]
 (work/'request.json').write_text(json.dumps(req,indent=2)+'\n')
 env={k:v for k,v in os.environ.items() if not k.startswith(('AGRV2K_','AG32_FABRIC_','NPR_','WEIRDO_AG32_'))}
 if 'darwin' in host:cmd=[str(engine/'bin/ag32-fabric'),'build',str(work/'request.json')]
 else:
  arch='arm64' if host.startswith('aarch64') else 'amd64'
  cmd=['docker','run','--rm','--platform','linux/'+arch,'-v',str(work)+':/work','-w','/work','ubuntu:24.04','/work/'+engine.name+'/bin/ag32-fabric','build','/work/request.json']
 with (s/('r2-smoke-'+host+'.log')).open('w') as log:subprocess.run(cmd,env=env,stdout=log,stderr=log,check=True,timeout=600)
 digest=hashlib.sha256((work/'fabric.bin').read_bytes()).hexdigest();assert digest=='adfc283ca644d6a98ef1f38cf1e1504a5068a8ee0f4d75acbf06aae9b0c999ec',(host,digest);shutil.rmtree(engine);print(host,digest,flush=True);return host,digest
with concurrent.futures.ThreadPoolExecutor(max_workers=2)as pool:results=dict(pool.map(check,hosts))
assert len(set(results.values()))==1,results
manifest=s/'r2-host-checks.json'
previous=json.loads(manifest.read_text()) if manifest.exists() else {}
previous.update(results)
manifest.write_text(json.dumps(previous,indent=2)+'\n')
