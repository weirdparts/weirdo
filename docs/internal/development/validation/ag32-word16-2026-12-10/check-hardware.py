from pathlib import Path
import serial,time,re,json,sys,hashlib
r=Path('/tmp/ag32-word16');mode=sys.argv[1];n=10 if mode.startswith('cpu') else 1 if mode=='negative' else 3
label=b'ram16 ' if mode.startswith('cpu') else b'ram16cycle '
expected=12800 if mode.startswith('cpu') else 10000000
bad_expected=expected if mode=='negative' else 0
out=[];raw=b''
with serial.Serial('/dev/cu.usbserial-TG1118a00',115200,timeout=.1) as p:
 p.reset_input_buffer()
 for i in range(n):
  p.write(b'm' if mode.startswith('cpu') else b'c');p.flush();one=b'';end=time.monotonic()+20
  while time.monotonic()<end:
   one+=p.read(1024)
   if label in one and b'\n' in one[one.index(label):]:break
  raw+=one;(r/(mode+'-rounds.txt')).write_bytes(raw)
  rows=re.findall(label+rb'([0-9a-f]{8}) ([0-9a-f]{8})',one);assert len(rows)==1,one
  count,bad=[int(x,16) for x in rows[0]];out.append({'comparisons':count,'bad':bad});print(out[-1],flush=True)
  assert count==expected and bad==bad_expected,out[-1]
fabric,=(r/mode/'target/weirdo/prototype').glob('fabric-*/fabric.bin')
firmware=r/mode/'target/weirdo/prototype/riscv32imac-unknown-none-elf/release/app.bin'
(r/(mode+'-results.json')).write_text(json.dumps({'rounds':out,'fabric_sha256':hashlib.sha256(fabric.read_bytes()).hexdigest(),'firmware_sha256':hashlib.sha256(firmware.read_bytes()).hexdigest()},indent=2)+'\n')
