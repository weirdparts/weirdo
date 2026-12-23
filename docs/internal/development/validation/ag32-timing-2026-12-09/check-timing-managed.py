from pathlib import Path as _Path
_repo = _Path(__file__).resolve().parents[5]
import os as _os
_tools = _Path(_os.environ.get('WEIRDO_REPLAY_TOOLS', _repo.parent / '.tools'))

from pathlib import Path
import os,subprocess,serial,time,re,json,shutil,hashlib
s=Path('/tmp/ag32-parity-1209');r=_repo
env={k:v for k,v in os.environ.items() if not k.startswith(('AGRV2K_','AG32_FABRIC_','NPR_','WEIRDO_AG32_'))}
env.update(PATH=str(_tools) + '/bin:'+env['PATH'],WEIRDO_AG32_PROBE_CFG='ag32/agrv2k-tigard.cfg')
images={}
print('Managed 2026.12.09-r1; engine, Yosys and OpenOCD overrides unset',flush=True)
def read(p,seconds,line=False):
 out=b'';end=time.time()+seconds
 while time.time()<end:
  out+=p.read(256)
  if line and b'\r\n' in out:break
 return out
for name in ['timing-base','timing-multi','timing-false']:
 d=s/'managed-timing'/name
 subprocess.run([str(s/'weirdo-timing'),'sync'],cwd=d,env=env,check=True)
 with serial.Serial('/dev/cu.usbserial-TG1118a00',115200,timeout=.2)as port:
  port.reset_input_buffer();run=subprocess.run([str(s/'weirdo-timing'),'run','--no-monitor'],cwd=d,env=env,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,timeout=600)
  print(run.stdout,end='',flush=True);run.check_returncode();uploaded=Path(re.findall(r'Fabric image: (.+)',run.stdout)[-1])
  print(name,'boot',repr(read(port,1)),flush=True)
  for command in ['1','3']:
   for n in range(10):
    port.write(command.encode());out=read(port,15,True);print(name,command,n+1,repr(out),flush=True)
    a,b=out.decode().split(':',1);count,trigger=map(int,a.split());assert 300<=count<=512 and count-trigger==301,(count,trigger)
    runs=[(int(level),int(length)) for level,length in re.findall(r'([01])x(\d+)',b)];assert len(runs)>20,runs
    for level,length in runs[1:]:
     expected={3} if level else {7}
     if command=='3':expected={1} if level else {2,3}
     assert length in expected,(command,level,length)
 for p in [uploaded]:
  log=(p.parent/'build.log').read_text();requests=json.loads((p.parent/'request.json').read_text())
  if name!='timing-base':
   assert 'paths' in requests
   matches=re.findall(r'Source-specific timing: (\d+) false and (\d+) multicycle',log);assert matches,(name,log[-3000:])
   column=0 if name=='timing-false'else 1;assert any(int(m[column])>0 for m in matches),matches
  images[name]={'sha256':hashlib.sha256(p.read_bytes()).hexdigest(),'path':str(p),'source_specific':name!='timing-base'}
 scratch=d/'target/weirdo/prototype/release'
 if scratch.exists():shutil.rmtree(scratch)
(s/'timing-managed-images.json').write_text(json.dumps(images,indent=2)+'\n')
print('PASS: 60 scope acquisitions across baseline, source-specific multicycle and false-path builds, expected trigger and sampled PWM runs',flush=True)
