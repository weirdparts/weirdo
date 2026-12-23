from pathlib import Path
import serial,time,re,json,sys
root=Path('/tmp/ag32-ram-policy');name=sys.argv[1];mode=sys.argv[2];rounds=int(sys.argv[3]);negative=int(sys.argv[4]);raw=b'';out=[];number=['old','new','hold'].index(mode)
with serial.Serial('/dev/cu.usbserial-TG1118a00',115200,timeout=.1) as port:
 port.reset_input_buffer()
 for i in range(rounds):
  port.write(b'c');port.flush();one=b'';end=time.monotonic()+45
  while time.monotonic()<end:
   one+=port.read(1024)
   if b'policycycle ' in one and b'\n' in one[one.index(b'policycycle '):]:break
  raw+=one;(root/(name+'-rounds.txt')).write_bytes(raw)
  rows=re.findall(rb'policycycle '+rb'([0-9a-f]{8}) '*3,one);assert len(rows)==1,one
  policy,count,bad=[int(x,16) for x in rows[0]];assert policy==number and count==10000000,(policy,count,bad)
  passed=bad==(10000000 if negative else 0)
  out.append({'policy':policy,'comparisons':count,'bad':bad})
  (root/(name+'-results.json')).write_text(json.dumps({'rounds':out,'negative':bool(negative),'passed':passed},indent=2)+'\n')
  print(out[-1],flush=True)
  if not passed:raise SystemExit(1)
