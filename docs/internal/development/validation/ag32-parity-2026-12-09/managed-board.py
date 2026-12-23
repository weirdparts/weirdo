from pathlib import Path as _Path
_repo = _Path(__file__).resolve().parents[5]
import os as _os
_tools = _Path(_os.environ.get('WEIRDO_REPLAY_TOOLS', _repo.parent / '.tools'))

from pathlib import Path
import os,subprocess,serial,time,hashlib,shutil,json
s=Path('/tmp/ag32-parity-1209');cli=s/'weirdo'
env={k:v for k,v in os.environ.items() if not k.startswith(('AGRV2K_','AG32_FABRIC_','NPR_','WEIRDO_AG32_'))}
env.update(PATH=str(_tools) + '/bin:'+env['PATH'],WEIRDO_AG32_PROBE_CFG='ag32/agrv2k-tigard.cfg')
print('Managed 2026.12.09. Engine, Yosys and OpenOCD overrides unset. Six fresh projects.',flush=True)
def read(port,seconds,lines=0):
 end=time.time()+seconds;out=b''
 while time.time()<end:
  out+=port.read(256)
  if lines and out.count(b'\r\n')>=lines:break
 return out
images={};cycle_total=0
for name in ['clk177','clk199','ram512','sdp512','ram1024','ram-cycle']:
 project=s/'managed'/name
 with serial.Serial('/dev/cu.usbserial-TG1118a00',115200,timeout=.2) as port:
  port.reset_input_buffer()
  subprocess.run([str(cli),'run','--no-monitor'],cwd=project,env=env,check=True,timeout=900)
  print(name,'boot',repr(read(port,1)),flush=True)
  commands=['k','f','b'] if name.startswith('clk') else ['t'] if name=='ram-cycle' else ['m']
  for cmd in commands:
   for i in range(10):
    port.write(cmd.encode());out=read(port,10,1);print(name,cmd,i+1,repr(out),flush=True)
    words=[int(w,16) for w in out.decode().split()]
    if cmd=='k':assert words==[int(name[3:])*1_000_000],words
    elif cmd=='f':assert len(words)==2 and abs(words[0]/words[1]-1)<.01,words
    elif cmd in ['b','m']:assert words==[0],words
    else:
     assert len(words)==3 and words[0]==0 and words[1]>=1_000_000 and words[2]==1,words
     cycle_total+=words[1]
 for p in (project/'target/weirdo/prototype').glob('fabric-*/fabric.bin'):images[name]={'path':str(p.relative_to(s)), 'sha256':hashlib.sha256(p.read_bytes()).hexdigest()}
 scratch=project/'target/weirdo/prototype/release'
 if scratch.exists():shutil.rmtree(scratch)
print('PASS: 1M bus checks per PLL rate; 87040 byte comparisons per 512 variant; 184320 two-array byte comparisons;',cycle_total,'continuous one-cycle reads',flush=True)
(s/'managed-images.json').write_text(json.dumps(images,indent=2)+'\n')
