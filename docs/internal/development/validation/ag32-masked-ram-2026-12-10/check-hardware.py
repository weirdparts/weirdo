from pathlib import Path
import serial,time,re,json,sys
root=Path(sys.argv[1]);out=[];raw=b''
with serial.Serial('/dev/cu.usbserial-TG1118a00',115200,timeout=.1) as p:
 p.reset_input_buffer()
 for i in range(10):
  p.write(b'm');p.flush();one=b'';end=time.monotonic()+30
  while time.monotonic()<end:
   one+=p.read(1024)
   if b'masked18 ' in one and b'\n' in one[one.index(b'masked18 '):]:break
  raw+=one;(root/'rounds.txt').write_bytes(raw)
  rows=re.findall(rb'masked18 ([0-9a-f]{8}) ([0-9a-f]{8})',one);assert len(rows)==1,one
  count,bad=map(lambda x:int(x,16),rows[0]);out.append({'comparisons':count,'bad':bad});print(out[-1],flush=True);assert count==55296 and bad==0,out[-1]
(root/'results.json').write_text(json.dumps(out,indent=2)+'\n')
