from pathlib import Path as _Path
_repo = _Path(__file__).resolve().parents[5]
import os as _os
_tools = _Path(_os.environ.get('WEIRDO_REPLAY_TOOLS', _repo.parent / '.tools'))

from pathlib import Path
import os,subprocess,shutil,time,serial,hashlib,json,sys
s=Path('/tmp/ag32-parity-1209');old=_tools / 'projects/wbig12';dest=s/'managed-timing/wbig12'
env={k:v for k,v in os.environ.items() if not k.startswith(('AGRV2K_','AG32_FABRIC_','NPR_','WEIRDO_AG32_'))}
env.update(PATH=str(_tools) + '/bin:'+env['PATH'],WEIRDO_AG32_PROBE_CFG='ag32/agrv2k-tigard.cfg')
for p in old.rglob('*'):
 rel=p.relative_to(old)
 if p.is_file() and rel.parts[0] in ['Cargo.toml','Cargo.lock','build.rs','weird.toml','boards','src','fabric']:
  (dest/rel).parent.mkdir(parents=True,exist_ok=True);shutil.copy(p,dest/rel)
if not(dest/'vendor').exists():shutil.copytree(s/'timing-managed-sdk/vendor',dest/'vendor')
p=dest/'weird.toml';p.write_text(p.read_text().replace('2026.12.08-r1','2026.12.09-r1'))
subprocess.run([str(s/'weirdo-timing'),'sync'],cwd=dest,env=env,check=True)
subprocess.run([str(s/'weirdo-timing'),'build'],cwd=dest,env=env,check=True,timeout=2400)
if '--build-only' in sys.argv:sys.exit(0)
with serial.Serial('/dev/cu.usbserial-TG1118a00',115200,timeout=.2)as port:
 port.reset_input_buffer();subprocess.run([str(s/'weirdo-timing'),'run','--no-monitor'],cwd=dest,env=env,check=True,timeout=300)
 end=time.time()+1;boot=b''
 while time.time()<end:boot+=port.read(256)
 print('boot',repr(boot),flush=True)
 for i in range(10):
  port.write(b'r');end=time.time()+10;out=b''
  while time.time()<end:
   out+=port.read(256)
   if b'\r\n' in out:break
  print(i+1,repr(out),flush=True);w=out.decode().split();assert len(w)==6 and w[0]=='round' and w[2]=='000003e8' and w[3]==w[4] and w[5]=='00000000',w
images={p.parent.name:hashlib.sha256(p.read_bytes()).hexdigest() for p in(dest/'target/weirdo/prototype').glob('fabric-*/fabric.bin')}
(s/'timing-managed-wbig12-images.json').write_text(json.dumps(images,indent=2)+'\n')
print('PASS: 10 wbig12 rounds, 1000 parallel updates per lane each, lane state/sum/CRC errors zero',flush=True)
