from pathlib import Path as _Path
_repo = _Path(__file__).resolve().parents[5]
import os as _os
_tools = _Path(_os.environ.get('WEIRDO_REPLAY_TOOLS', _repo.parent / '.tools'))
_home = _Path.home()

import os,sys,time,subprocess,serial,json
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
for mhz in [177,199]:
 with serial.Serial('/dev/cu.usbserial-TG1118a00',115200,timeout=.2) as s:
  s.reset_input_buffer()
  subprocess.run([str(root/'target/release/weirdo'),'run','--no-monitor'],cwd=f'/tmp/ag32-parity-1209/clk{mhz}',env=env,check=True,timeout=600)
  print(mhz,'boot',repr(read(s,1)),flush=True)
  for cmd in ['k','f','b']:
   for n in range(10):
    s.write(cmd.encode());out=read(s,10,1);print(mhz,cmd,n+1,repr(out),flush=True)
    words=out.decode().split()
    if cmd=='k':assert words==[f'{mhz*1000000:08x}'],words
    elif cmd=='f':
     assert len(words)==2,words
     a,b=[int(w,16) for w in words];assert abs(a/b-1)<.01,(a,b)
    else:assert words==['00000000'],words
print('PASS: both PLLs locked, 10 rate comparisons and 1000000 bus round trips at each clock',flush=True)
