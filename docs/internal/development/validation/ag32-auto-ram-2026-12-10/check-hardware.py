from pathlib import Path
import serial,time,re,json,hashlib
root=Path('/tmp/ag32-auto-place');out=[];raw=b''
fabric,=(root/'project/target/weirdo/prototype').glob('fabric-*/fabric.bin')
assert hashlib.sha256(fabric.read_bytes()).hexdigest()=='9349cba3b72caebd808b350b3fe0ea99b44d7832a523f496aec009aeed3efebe'
with serial.Serial('/dev/cu.usbserial-TG1118a00',115200,timeout=.1) as p:
 p.reset_input_buffer()
 for i in range(10):
  p.write(b'm');p.flush();one=b'';end=time.monotonic()+20
  while time.monotonic()<end:
   one+=p.read(1024)
   if b'ram18 ' in one and b'\n' in one[one.index(b'ram18 '):]:break
  raw+=one;(root/'rounds.txt').write_bytes(raw)
  rows=re.findall(rb'ram18 ([0-9a-f]{8}) ([0-9a-f]{8})',one);assert len(rows)==1,one
  count,bad=map(lambda x:int(x,16),rows[0]);out.append({'comparisons':count,'bad':bad});print(out[-1],flush=True);assert count==13824 and bad==0,out[-1]
(root/'results.json').write_text(json.dumps(out,indent=2)+'\n')
