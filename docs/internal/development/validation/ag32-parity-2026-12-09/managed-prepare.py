from pathlib import Path as _Path
_repo = _Path(__file__).resolve().parents[5]

from pathlib import Path
import shutil,subprocess,os
s=Path('/tmp/ag32-parity-1209');r=_repo
env={k:v for k,v in os.environ.items() if not k.startswith(('AGRV2K_','AG32_FABRIC_','NPR_','WEIRDO_AG32_'))}
for name in ['clk177','clk199','ram512','sdp512','ram1024','ram-cycle']:
 dest=s/'managed'/name;dest.mkdir(parents=True,exist_ok=True)
 for p in (s/name).rglob('*'):
  rel=p.relative_to(s/name)
  if p.is_file() and rel.parts[0] in ['Cargo.toml','Cargo.lock','build.rs','weird.toml','boards','src','fabric']:
   (dest/rel).parent.mkdir(parents=True,exist_ok=True);shutil.copy(p,dest/rel)
 p=dest/'weird.toml';p.write_text(p.read_text().replace('2026.12.08-r1','2026.12.09'))
 with(s/('managed-'+name+'-sync.log')).open('w')as log:subprocess.run([str(r/'target/release/weirdo'),'sync'],cwd=dest,env=env,check=True,stdout=log,stderr=log)
print('Prepared six clean projects pinned to 2026.12.09',flush=True)
