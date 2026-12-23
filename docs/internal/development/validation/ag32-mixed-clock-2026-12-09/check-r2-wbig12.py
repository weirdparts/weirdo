from pathlib import Path as _Path
_repo = _Path(__file__).resolve().parents[5]
import os as _os
_tools = _Path(_os.environ.get('WEIRDO_REPLAY_TOOLS', _repo.parent / '.tools'))

from pathlib import Path
import os,subprocess,shutil,time,serial,hashlib,json,sys,re
s=Path('/tmp/ag32-parity-1209');old=_tools / 'projects/wbig12';dest=s/'managed-r2/wbig12'
env={k:v for k,v in os.environ.items() if not k.startswith(('AGRV2K_','AG32_FABRIC_','NPR_','WEIRDO_AG32_'))}
env.update(PATH=str(_tools) + '/bin:'+env['PATH'],WEIRDO_AG32_PROBE_CFG='ag32/agrv2k-tigard.cfg')
for p in old.rglob('*'):
 rel=p.relative_to(old)
 if p.is_file() and rel.parts[0] in ['Cargo.toml','Cargo.lock','build.rs','weird.toml','boards','src','fabric']:
  (dest/rel).parent.mkdir(parents=True,exist_ok=True);shutil.copy(p,dest/rel)
if not(dest/'vendor').exists():shutil.copytree(s/'sdk-r2/vendor',dest/'vendor')
p=dest/'weird.toml';p.write_text(p.read_text().replace('2026.12.08-r1','2026.12.09-r2'))
subprocess.run([str(s/'weirdo-r2'),'sync'],cwd=dest,env=env,check=True)
subprocess.run([str(s/'weirdo-r2'),'build'],cwd=dest,env=env,check=True,timeout=2400)
if '--build-only' in sys.argv:sys.exit(0)
with serial.Serial('/dev/cu.usbserial-TG1118a00',115200,timeout=.2)as port:
 port.reset_input_buffer();run=subprocess.run([str(s/'weirdo-r2'),'run','--no-monitor'],cwd=dest,env=env,check=True,timeout=300,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True)
 print(run.stdout,end='',flush=True);uploaded=Path(re.findall(r'Fabric image: (.+)',run.stdout)[-1])
 end=time.time()+1;boot=b''
 while time.time()<end:boot+=port.read(256)
 print('boot',repr(boot),flush=True)
 for i in range(10):
  port.write(b'r');end=time.time()+10;out=b''
  while time.time()<end:
   out+=port.read(256)
   if b'\r\n' in out:break
  print(i+1,repr(out),flush=True);w=out.decode().split();assert len(w)==6 and w[0]=='round' and w[2]=='000003e8' and w[3]==w[4] and w[5]=='00000000',w
digest=hashlib.sha256(uploaded.read_bytes()).hexdigest()
assert digest=='52363c2eca47f36c84e64c40223fb3c0fdadbafa5d7e22f41e3a01862ce4a3ff',digest
images={'image':str(uploaded),'image_sha256':digest}
(s/'r2-wbig12-images.json').write_text(json.dumps(images,indent=2)+'\n')
print('PASS: 10 wbig12 rounds, 1000 parallel updates per lane each, lane state/sum/CRC errors zero',flush=True)

scratch=dest/'target/weirdo/prototype/release'
if scratch.exists():shutil.rmtree(scratch)
