from pathlib import Path as _Path
_repo = _Path(__file__).resolve().parents[5]

from pathlib import Path
import time,re,hashlib,subprocess,os,json
root=_repo;dist=Path('/tmp/ag32-parity-1209/dist-timing-r2')
assert len(list(dist.glob('*.sha256')))==4
p=root/'crates/weirdo/src/toolchain/2026.12.09-r2.toml';s=p.read_text();out={}
for f in dist.glob('*.tar.xz'):
 sha=hashlib.sha256(f.read_bytes()).hexdigest();assert (Path(str(f)+'.sha256')).read_text().split()[0]==sha
 host=f.name.removeprefix('ag32-fabric-2026.12.09-r2-').removesuffix('.tar.xz')
 pattern=r'(\[hosts\.'+re.escape(host)+r'\.ag32-fabric\]\nurl = "[^"\n]+"\nsha256 = ")[0-9a-f]+(")'
 s,n=re.subn(pattern,lambda m:m[1]+sha+m[2],s);assert n==1,host
 out[f.name]=sha
p.write_text(s);Path('/tmp/ag32-parity-1209/r2-archives.json').write_text(json.dumps(out,indent=2)+'\n')
env=dict(os.environ,CARGO_PROFILE_RELEASE_DEBUG='0',CARGO_PROFILE_RELEASE_STRIP='true')
with open('/tmp/ag32-parity-1209/r2-cli-final-compile.log','w') as log:
 r=subprocess.run(['cargo','build','--locked','--release','-p','weirdo'],cwd=root,env=env,stdout=log,stderr=log)
 if r.returncode:raise SystemExit(r.returncode)
import shutil
shutil.copy2(root/'target/release/weirdo','/tmp/ag32-parity-1209/weirdo-r2')
print('Final CLI compiled with all four verified archive digests',flush=True)
