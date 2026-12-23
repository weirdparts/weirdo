from pathlib import Path as _Path
_repo = _Path(__file__).resolve().parents[5]
_home = _Path.home()

from pathlib import Path
import shutil,gzip,json,hashlib
repo=_repo;src=Path('/tmp/ag32-word16');dst=repo/'docs/internal/development/validation/ag32-word16-2026-12-10';dst.mkdir(exist_ok=True)
def cp(p,rel):
 q=dst/rel;q.parent.mkdir(parents=True,exist_ok=True);shutil.copyfile(p,q)
for p in src.glob('*.log'):cp(p,'logs/'+p.name)
for n in ['run.py','check-hardware.py','replay.py','archive.py','mapped-memory.json','removed-completed-device-caches.json','removed-completed-host-caches.json']:cp(src/n,n)
for tag in ['cpu','cycle','negative','cpu20','cycle20']:
 p=src/tag
 for n in ['weird.toml','Cargo.toml','Cargo.lock','build.rs','src/main.rs','boards/diretta.toml','fabric/ram18.v']:cp(p/n,tag+'/project/'+n)
 fabric,=(p/'target/weirdo/prototype').glob('fabric-*/fabric.bin')
 for n in ['fabric.bin','top.v','board.pcf','request.json','build.log']:cp(fabric.parent/n,tag+'/'+n)
 for n in ['app','app.bin']:cp(p/'target/weirdo/prototype/riscv32imac-unknown-none-elf/release'/n,tag+'/'+n)
 for n in ['rounds.txt','results.json']:cp(src/(tag+'-'+n),tag+'/'+n)
 replay=src/(tag+'-replay/capture')
 if replay.exists():
  for f in replay.iterdir():
   if f.suffix=='.json' and not f.name.endswith('.meta.json'):
    q=dst/tag/'replay'/(f.name+'.gz');q.parent.mkdir(parents=True,exist_ok=True);q.write_bytes(gzip.compress(f.read_bytes(),mtime=0))
   else:cp(f,tag+'/replay/'+f.name)
 for f in (src/('generated-'+tag)).glob('*'):
  if f.is_file():cp(f,tag+'/generated/'+f.name)
cli=Path('/tmp/ag32-release-1210-r1b/weirdo-tested');engine=_home / '.weirdo/toolchains/2026.12.10-r1/aarch64-apple-darwin/ag32-fabric/bin/ag32-fabric'
env={'toolchain_pin':'2026.12.10-r1','probe_config':'ag32/agrv2k-tigard.cfg','ordinary_builds':{'engine_override':False,'yosys_override':False,'sdk_override':False},'cli_sha256':hashlib.sha256(cli.read_bytes()).hexdigest(),'released_engine_sha256':hashlib.sha256(engine.read_bytes()).hexdigest(),'replay_engine_sha256':hashlib.sha256(Path('/tmp/ag32-auto-place/target/release/ag32-fabric').read_bytes()).hexdigest()}
(dst/'environment.json').write_text(json.dumps(env,indent=2)+'\n');(dst/'.gitattributes').write_text('*/rounds.txt -text -diff\n')
print(dst)
