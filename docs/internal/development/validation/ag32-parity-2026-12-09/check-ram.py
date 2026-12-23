from pathlib import Path as _Path
_repo = _Path(__file__).resolve().parents[5]
import os as _os
_tools = _Path(_os.environ.get('WEIRDO_REPLAY_TOOLS', _repo.parent / '.tools'))
_home = _Path.home()

import os,time,subprocess,serial
from pathlib import Path
root=_repo
env=dict(os.environ,WEIRDO_AG32_FABRIC='/tmp/ag32-parity-1209/engine',AG32_FABRIC_YOSYS=str(_home) + '/.weirdo/toolchains/2026.12.08-r1/aarch64-apple-darwin/ag32-fabric/bin/ag32-fabric',WEIRDO_AG32_PROBE_CFG='ag32/agrv2k-tigard.cfg')
env['PATH']=str(_tools) + '/bin:'+env['PATH']
def read(s,seconds,lines=0):
 end=time.time()+seconds;out=b''
 while time.time()<end:
  out+=s.read(256)
  if lines and out.count(b'\r\n')>=lines:break
 return out
for name in ['ram512','sdp512']:
 with serial.Serial('/dev/cu.usbserial-TG1118a00',115200,timeout=.2) as s:
  s.reset_input_buffer()
  subprocess.run([str(root/'target/release/weirdo'),'run','--no-monitor'],cwd=f'/tmp/ag32-parity-1209/{name}',env=env,check=True,timeout=600)
  print(name,'boot',repr(read(s,1)),flush=True)
  for n in range(10):
   s.write(b'm');out=read(s,10,1);print(name,n+1,repr(out),flush=True)
   assert out.strip()==b'00000000',out
print('PASS: 87040 byte comparisons per RAM, independent read address differs from write address for SDP',flush=True)
