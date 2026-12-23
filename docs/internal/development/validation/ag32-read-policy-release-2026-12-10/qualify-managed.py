from pathlib import Path as _Path
_repo = _Path(__file__).resolve().parents[5]

from pathlib import Path
import hashlib,json,os,re,shutil,subprocess,time,serial
root=Path('/tmp/ag32-release-1210-r2');repo=_repo;project=root/'managed/project';cli=root/'weirdo-tested'
env={k:v for k,v in os.environ.items() if not k.startswith(('AGRV2K_','AG32_FABRIC_','NPR_','NEXTPNR_','WEIRDO_AG32_')) and k not in ['WEIRDO_SDK','YOSYS','YOSYS_DIR','WEIRD_AGRV2K_YOSYS','CARGO_TARGET_DIR']}
env['WEIRDO_AG32_PROBE_CFG']='ag32/agrv2k-tigard.cfg';env['XDG_CACHE_HOME']=str(root/'managed-devdb-cache')
(root/'managed-environment.json').write_text(json.dumps({'development_overrides':False,'probe_config':env['WEIRDO_AG32_PROBE_CFG'],'engine_cache':env['XDG_CACHE_HOME']},indent=2)+'\n')
def digest(p):return hashlib.sha256(p.read_bytes()).hexdigest()
def run(args,log,cwd=project):
 with log.open('w')as f:p=subprocess.run([str(cli)]+args,cwd=cwd,env=env,stdout=f,stderr=f)
 assert p.returncode==0,(args,log,p.returncode)
project.parent.mkdir(exist_ok=True)
assert not project.exists()
run(['init',str(project),'--board','diretta','--runtime','rust'],root/'managed-init.log',root)
assert 'version = "2026.12.10-r2"' in (project/'weird.toml').read_text()
(root/'generated-weird.toml').write_bytes((project/'weird.toml').read_bytes())
for name,source,expected,kind,policy in [
 ('write-first',Path('/tmp/ag32-ram-policy/cases/fixed-new/project'),'6010aa39c74bd173ea9b524597fd9c598b862a8349887aa62e84026af559fd8f','cpu',1),
 ('no-change',Path('/tmp/ag32-ram-policy/cases/fixed-hold/project'),'4e604a0ab1a88feb14d5c6b7a7a769e9f64b87d494030c26001411f3d0a8faeb','cpu',2),
 ('wbig12',Path('/tmp/ag32-release-1210-r1b/managed/wbig12'),'52363c2eca47f36c84e64c40223fb3c0fdadbafa5d7e22f41e3a01862ce4a3ff','lanes',None),
]:
 dest=root/'managed'/name;dest.mkdir(exist_ok=True)
 for n in ['src/main.rs','weird.toml','Cargo.toml','build.rs','boards/diretta.toml']:
  target=project/n;target.parent.mkdir(parents=True,exist_ok=True);shutil.copyfile(source/n,target)
 (project/'weird.toml').write_text((project/'weird.toml').read_text().replace('2026.12.10-r1','2026.12.10-r2'))
 shutil.rmtree(project/'fabric',ignore_errors=True);shutil.copytree(source/'fabric',project/'fabric')
 run(['build'],dest/'cli-build.log')
 image=Path(re.findall(r'Fabric image: (.+)',(dest/'cli-build.log').read_text())[-1]);assert digest(image)==expected,(name,digest(image))
 if kind=='lanes':assert digest(image.parent/'top.v')=='4bc1bcfc7c6913f953eafe7d545aa767d647e3a6a2a44c2b2e2e965d1ac16652'
 elf=project/'target/weirdo/prototype/riscv32imac-unknown-none-elf/release/app'
 run(['run',str(elf),'--no-monitor'],dest/'run.log')
 raw=b'';results=[]
 with serial.Serial('/dev/cu.usbserial-TG1118a00',115200,timeout=.1)as port:
  port.reset_input_buffer()
  for i in range(10):
   port.write(b'm' if kind=='cpu' else b'r');port.flush();one=b'';end=time.monotonic()+30;label=b'policy18 ' if kind=='cpu' else b'round '
   while time.monotonic()<end:
    one+=port.read(1024)
    if label in one and b'\n' in one[one.index(label):]:break
   raw+=one;(dest/'rounds.txt').write_bytes(raw)
   if kind=='cpu':
    rows=re.findall(rb'policy18 ((?:[0-9a-f]{8} ){5}[0-9a-f]{8})',one);assert len(rows)==1,one;values=[int(x,16)for x in rows[0].split()];assert values==[policy,55296,0,0,0,0],values
   else:
    rows=re.findall(rb'round ((?:[0-9a-f]{8} ){4}[0-9a-f]{8})',one);assert len(rows)==1,one;values=[int(x,16)for x in rows[0].split()];assert values[0]==i+1 and values[1]==1000 and values[2]==values[3] and values[4]==0,values
   results.append(values)
 for n in ['fabric.bin','top.v','board.pcf','request.json','build.log']:shutil.copyfile(image.parent/n,dest/n)
 for n in ['app','app.bin']:shutil.copyfile(elf.parent/n,dest/n)
 for n in ['src/main.rs','weird.toml','Cargo.toml','Cargo.lock','build.rs','boards/diretta.toml']:
  target=dest/'project'/n;target.parent.mkdir(parents=True,exist_ok=True);shutil.copyfile(project/n,target)
 shutil.copytree(project/'fabric',dest/'project/fabric',dirs_exist_ok=True)
 sdk=project/'vendor/weird-hal';files=[p for p in sdk.rglob('*')if p.is_file()];verified=[]
 for p in files:
  relative=p.relative_to(sdk);original=repo/relative;assert original.is_file() and p.read_bytes()==original.read_bytes(),relative
  verified.append({'file':str(relative),'sha256':digest(p)})
 (dest/'sdk-verified.json').write_text(json.dumps(verified,indent=2)+'\n')
 (dest/'results.json').write_text(json.dumps({'kind':kind,'rounds':results,'fabric_sha256':digest(image),'firmware_sha256':digest(elf.parent/'app.bin'),'sdk_files':len(verified),'development_overrides':False},indent=2)+'\n')
 print(name,'PASS',len(results),'rounds',len(verified),'SDK source files',flush=True)
print('PASS: default managed R2 policies and original-cycle wbig12; board left running wbig12',flush=True)
