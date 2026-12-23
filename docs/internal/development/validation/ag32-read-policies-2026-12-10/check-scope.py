from pathlib import Path as _Path
_home = _Path.home()

from pathlib import Path
import serial,time,subprocess,json,re,hashlib,shutil
root=Path('/tmp/ag32-ram-policy');dest=root/'legacy/scope';dest.mkdir(parents=True,exist_ok=True)
image=root/'scope-smoke/fabric.bin';fw=root/'project/target/weirdo/prototype/riscv32imac-unknown-none-elf/release/app.bin'
shutil.copyfile(image,dest/'fabric.bin');shutil.copyfile(fw,dest/'firmware.bin');shutil.copyfile(root/'project/src/main.rs',dest/'main.rs');shutil.copyfile(root/'project/weird.toml',dest/'weird.toml')
args=[str(_home) + '/.weirdo/toolchains/2026.12.09-r2/aarch64-apple-darwin/ag32-openocd/bin/openocd','-f','ag32/agrv2k-tigard.cfg']
for c in ['reset halt',f'load_image {image} 0x20002000 bin',f'load_image {fw} 0x20000000 bin','reg pc 0x20000000','reg sp 0x20020000','resume','sleep 800','shutdown']:args+=['-c',c]
p=subprocess.run(args,capture_output=True,text=True,timeout=30);(dest/'load.log').write_text(p.stdout+p.stderr);assert p.returncode==0 and 'Error:' not in p.stdout+p.stderr
raw=b'';results=[]
with serial.Serial('/dev/cu.usbserial-TG1118a00',115200,timeout=.1)as port:
 port.reset_input_buffer()
 for clocks in [1,3]:
  for run in range(10):
   port.write(str(clocks).encode());port.flush();one=b'';end=time.monotonic()+20
   while time.monotonic()<end:
    one+=port.read(2048)
    if b'scopecheck ' in one and b'\n' in one[one.index(b'scopecheck '):]:break
   raw+=one;(dest/'rounds.txt').write_bytes(raw)
   rows=re.findall(rb'scopecheck ([0-9a-f]{8}) ([0-9a-f]{8}) ([0-9a-f]{8}) ([0-9a-f]+)',one);assert len(rows)==1,one
   d,n,t=[int(x,16)for x in rows[0][:3]];samples=bytes.fromhex(rows[0][3].decode());assert d==clocks and n==len(samples)==512 and t==211,(d,n,t)
   assert set(samples)<={0,1} and samples[:211]==bytes(211) and samples[211]==1,samples.hex()
   tail=samples[-128:];phases=[phase for phase in range(10)if all(value==int((i*d+phase)%10<3) for i,value in enumerate(tail))];assert phases,(clocks,tail.hex())
   wrong=[phase for phase in range(10)if all(value==int((i*d+phase)%10<4) for i,value in enumerate(tail))];assert not wrong
   results.append({'clocks_per_sample':d,'samples':n,'trigger':t,'matching_phases':phases,'wrong_duty_rejected':True})
   print(results[-1],flush=True)
(dest/'results.json').write_text(json.dumps({'rounds':results,'fabric_sha256':hashlib.sha256(image.read_bytes()).hexdigest(),'firmware_sha256':hashlib.sha256(fw.read_bytes()).hexdigest()},indent=2)+'\n')
