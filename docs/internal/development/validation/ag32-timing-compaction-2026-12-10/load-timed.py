from pathlib import Path as _Path
_repo = _Path(__file__).resolve().parents[5]
import os as _os
_tools = _Path(_os.environ.get('WEIRDO_REPLAY_TOOLS', _repo.parent / '.tools'))
_home = _Path.home()

from pathlib import Path
import subprocess,re,sys,hashlib,json,time
image=Path(sys.argv[1]).resolve();tag=sys.argv[2];assert tag in ['wbig10n-seed3','wbig10n-seed4','wbig10n-seed7','wbig12']
root=Path('/tmp/ag32-timing-compact/hardware')/tag;root.mkdir(parents=True,exist_ok=True)
base=_tools / 'projects/wbig10n' if tag!='wbig12' else Path('/tmp/ag32-parity-1209/managed-r2/wbig12')
fw=_repo / 'docs/internal/development/validation/ag32-feedback-2026-12-10/hardware/wbig10n-seed7/firmware.bin'
assert len(image.read_bytes())==99944
if tag!='wbig12':assert hashlib.sha256(fw.read_bytes()).hexdigest()=='c6cdf341295b5f8f1e306102406d3b312ca7f3e0118a48c2e7e3efd3c7bda968'
(root/'firmware.bin').write_bytes(fw.read_bytes());(root/'fabric.bin').write_bytes(image.read_bytes())
(root/'firmware-main.rs').write_bytes((_repo / 'docs/internal/development/validation/ag32-feedback-2026-12-10/hardware/wbig10n-seed7/firmware-main.rs').read_bytes())
ocd=str(_home) + '/.weirdo/toolchains/2026.12.09-r2/aarch64-apple-darwin/ag32-openocd/bin/openocd'
def call(commands):
 args=[ocd,'-f','ag32/agrv2k-tigard.cfg']
 for c in commands+['shutdown']:args+=['-c',c]
 p=subprocess.run(args,capture_output=True,text=True,timeout=30);s=p.stdout+p.stderr
 with (root/'load.log').open('a') as log:log.write(s)
 assert p.returncode==0 and 'Error:' not in s,s
 return s
s=call(['halt','mdw 0x03000100']);assert re.search(r'0x03000100:\s+40200001',s)
call(['reset halt',f'load_image {image} 0x20002000 bin',f'load_image {fw} 0x20000000 bin','reg pc 0x20000000','reg sp 0x20020000','resume','sleep 800'])
s=call(['halt','mdw 0x40010010','mdw 0x0300000c','resume']);assert re.search(r'0x40010010:\s+000f0002',s),s
import serial
with serial.Serial('/dev/cu.usbserial-TG1118a00',115200,timeout=.1) as port:
 time.sleep(.1);port.reset_input_buffer();raw=b''
 for i in range(10):
  port.write(b'r');port.flush();deadline=time.monotonic()+20;one=b''
  while time.monotonic()<deadline:
   one+=port.read(1024)
   if b'round ' in one and b'\n' in one[one.index(b'round '):]:break
  raw+=one
  rows=re.findall(rb'round ([0-9a-f]{8}) ([0-9a-f]{8}) ([0-9a-f]{8}) ([0-9a-f]{8}) ([0-9a-f]{8})',one)
  (root/'rounds.txt').write_bytes(raw)
  assert len(rows)==1,(i,one)
  rnd,steps,got,expected,bad=rows[0];assert int(rnd,16)==i+1 and int(steps,16)==1000 and got==expected and int(bad,16)==0,rows
out={'design':tag,'rounds':10,'parallel_steps':10000,'bad':0,'fabric_sha256':hashlib.sha256(image.read_bytes()).hexdigest(),'firmware_sha256':hashlib.sha256(fw.read_bytes()).hexdigest()}
(root/'results.json').write_text(json.dumps(out,indent=2)+'\n');print(json.dumps(out),flush=True)
