from pathlib import Path as _Path
_repo = _Path(__file__).resolve().parents[5]
_home = _Path.home()

from pathlib import Path
import subprocess,re,hashlib,json,time,serial,shutil
repo=_repo;root=Path('/tmp/ag32-ram-policy/legacy')
ocd=str(_home) + '/.weirdo/toolchains/2026.12.09-r2/aarch64-apple-darwin/ag32-openocd/bin/openocd'
for name,label,count,fwpath in [('direct18',b'ram18 ',13824,repo/'docs/internal/development/validation/ag32-auto-ram-2026-12-10/managed/app.bin'),('word16',b'ram16 ',12800,repo/'docs/internal/development/validation/ag32-word16-2026-12-10/cpu/app.bin')]:
 dest=root/name;dest.mkdir(parents=True,exist_ok=True);image=Path('/tmp/ag32-auto-place/target/tmp')/('fabric-'+name)/'design/fabric.bin'
 shutil.copyfile(image,dest/'fabric.bin');shutil.copyfile(fwpath,dest/'firmware.bin')
 def call(commands):
  args=[ocd,'-f','ag32/agrv2k-tigard.cfg']
  for c in commands+['shutdown']:args+=['-c',c]
  p=subprocess.run(args,capture_output=True,text=True,timeout=30);s=p.stdout+p.stderr
  with (dest/'load.log').open('a')as f:f.write(s)
  assert p.returncode==0 and 'Error:' not in s,s
  return s
 call(['reset halt',f'load_image {image} 0x20002000 bin',f'load_image {fwpath} 0x20000000 bin','reg pc 0x20000000','reg sp 0x20020000','resume','sleep 800'])
 raw=b'';rows=[]
 with serial.Serial('/dev/cu.usbserial-TG1118a00',115200,timeout=.1)as p:
  p.reset_input_buffer()
  for i in range(10):
   p.write(b'm');p.flush();one=b'';end=time.monotonic()+30
   while time.monotonic()<end:
    one+=p.read(1024)
    if label in one and b'\n' in one[one.index(label):]:break
   raw+=one;(dest/'rounds.txt').write_bytes(raw);matches=re.findall(label+rb'([0-9a-f]{8}) ([0-9a-f]{8})',one);assert len(matches)==1,one
   got,bad=[int(x,16)for x in matches[0]];assert got==count and bad==0,(got,bad)
   rows.append({'comparisons':got,'bad':bad})
 result={'rounds':rows,'fabric_sha256':hashlib.sha256(image.read_bytes()).hexdigest(),'firmware_sha256':hashlib.sha256(fwpath.read_bytes()).hexdigest()}
 (dest/'results.json').write_text(json.dumps(result,indent=2)+'\n');print(name,result['fabric_sha256'],'PASS',flush=True)
