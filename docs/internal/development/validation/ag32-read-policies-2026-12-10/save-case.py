from pathlib import Path
import json,shutil,re,sys,hashlib,gzip
root=Path('/tmp/ag32-ram-policy');name=sys.argv[1];dest=root/'cases'/name;dest.mkdir(parents=True,exist_ok=True);project=root/'project'
log=(root/(name+'-build.log')).read_text();image=Path(re.findall(r'Fabric image: (.+)',log)[-1]);fabric=image.parent
for n in ('fabric.bin','request.json','top.v','board.pcf','build.log'):
 shutil.copyfile(fabric/n,dest/n)
for n in ('app','app.bin'):shutil.copyfile(project/'target/weirdo/prototype/riscv32imac-unknown-none-elf/release'/n,dest/n)
for n in ('weird.toml','Cargo.toml','Cargo.lock','build.rs','src/main.rs','fabric/ram18.v','boards/diretta.toml'):
 p=dest/'project'/n;p.parent.mkdir(parents=True,exist_ok=True);shutil.copyfile(project/n,p)
if (root/'active-replay').exists():
 shutil.copytree(root/'active-replay',dest/'replay',dirs_exist_ok=True)
 for p in (dest/'replay').glob('*.json'):
  if not p.name.endswith('.meta.json'):
   p.with_suffix('.json.gz').write_bytes(gzip.compress(p.read_bytes(),mtime=0));p.unlink()
for suffix in ('build.log','run.log','rounds.txt','results.json'):
 p=root/(name+'-'+suffix)
 if p.exists():shutil.copyfile(p,dest/suffix if suffix!='build.log' else dest/'cli-build.log')
info={'fabric_sha256':hashlib.sha256((dest/'fabric.bin').read_bytes()).hexdigest(),'firmware_sha256':hashlib.sha256((dest/'app.bin').read_bytes()).hexdigest()}
(dest/'digests.json').write_text(json.dumps(info,indent=2)+'\n');print(info)
