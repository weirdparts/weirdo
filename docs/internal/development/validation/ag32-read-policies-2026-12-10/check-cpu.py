from pathlib import Path
import serial,time,re,json,sys
root=Path('/tmp/ag32-ram-policy');mode=sys.argv[1];rounds=int(sys.argv[2]);policy=['old','new','hold'].index(mode);raw=b'';out=[]
with serial.Serial('/dev/cu.usbserial-TG1118a00',115200,timeout=.1) as port:
 port.reset_input_buffer()
 for i in range(rounds):
  port.write(b'm');port.flush();one=b'';deadline=time.monotonic()+45
  while time.monotonic()<deadline:
   one+=port.read(1024)
   if b'policy18 ' in one and b'\n' in one[one.index(b'policy18 '):]:break
  raw+=one;(root/(mode+'-rounds.txt')).write_bytes(raw)
  rows=re.findall(rb'policy18 '+rb'([0-9a-f]{8}) '*6,one)
  assert len(rows)==1,one
  values=[int(x,16) for x in rows[0]];assert values[0]==policy and values[1]==55296,values
  out.append({'policy':values[0],'comparisons':values[1],'initial_bad':values[2],'before_bad':values[3],'snapshot_bad':values[4],'stored_bad':values[5]})
  (root/(mode+'-results.json')).write_text(json.dumps({'rounds':out,'passed':all(v==0 for v in values[2:])},indent=2)+'\n')
  print(out[-1],flush=True)
  if any(values[2:]):raise SystemExit(1)
