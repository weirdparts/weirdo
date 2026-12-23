from pathlib import Path
import serial,time,re,json
root=Path('/tmp/ag32-release-1210-r1b/hardware/stream');root.mkdir(parents=True,exist_ok=True);out=[];raw=b''
with serial.Serial('/dev/cu.usbserial-TG1118a00',115200,timeout=.1) as p:
 p.reset_input_buffer()
 for i in range(3):
  p.write(b'm');p.flush();one=b'';end=time.monotonic()+20
  while time.monotonic()<end:
   one+=p.read(1024)
   if b'stream18 ' in one and b'\n' in one[one.index(b'stream18 '):]:break
  raw+=one;(root/'stream-rounds.txt').write_bytes(raw)
  rows=re.findall(rb'stream18 ([0-9a-f]{8}) ([0-9a-f]{8})',one);assert len(rows)==1,one
  count,bad=map(lambda x:int(x,16),rows[0]);out.append({'comparisons':count,'bad':bad});print(out[-1],flush=True);assert count==10000000 and bad==0,out[-1]
(root/'stream-results.json').write_text(json.dumps(out,indent=2)+'\n')
