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
with serial.Serial('/dev/cu.usbserial-TG1118a00',115200,timeout=.2) as s:
 s.reset_input_buffer()
 subprocess.run([str(root/'target/release/weirdo'),'run','--no-monitor'],cwd='/tmp/ag32-parity-1209/ram-cycle',env=env,check=True,timeout=600)
 print('boot',repr(read(s,1)),flush=True)
 total=0
 for n in range(10):
  s.write(b't');out=read(s,10,1);print('cycle',n+1,repr(out),flush=True)
  words=[int(w,16) for w in out.decode().split()]
  assert len(words)==3 and words[0]==0 and words[1]>=1_000_000 and words[2]==1,words
  total+=words[1]
print('PASS:',total,'continuous one-read-per-clock comparisons, expected one-cycle latency, both arrays',flush=True)
