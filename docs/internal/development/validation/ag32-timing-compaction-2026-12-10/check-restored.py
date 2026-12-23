import serial,time,re,pathlib,json,hashlib
root=pathlib.Path('/tmp/ag32-timing-compact');raw=b''
with serial.Serial('/dev/cu.usbserial-TG1118a00',115200,timeout=.1) as port:
 port.reset_input_buffer()
 for i in range(10):
  port.write(b'r');port.flush();one=b'';deadline=time.monotonic()+20
  while time.monotonic()<deadline:
   one+=port.read(1024)
   if b'round ' in one and b'\n' in one[one.index(b'round '):]:break
  raw+=one;(root/'restore-wbig12-rounds.txt').write_bytes(raw)
  rows=re.findall(rb'round ([0-9a-f]{8}) ([0-9a-f]{8}) ([0-9a-f]{8}) ([0-9a-f]{8}) ([0-9a-f]{8})',one)
  assert len(rows)==1,(i,one)
  rnd,steps,got,expected,bad=rows[0]
  assert int(rnd,16)==i+1 and int(steps,16)==1000 and got==expected and int(bad,16)==0,rows
fw=pathlib.Path('/tmp/ag32-release-1210-r1b/managed/wbig12/target/weirdo/prototype/riscv32imac-unknown-none-elf/release/app.bin')
(root/'restore-results.json').write_text(json.dumps({'rounds':10,'parallel_steps':10000,'bad':0,'firmware_sha256':hashlib.sha256(fw.read_bytes()).hexdigest(),'fabric_sha256':'52363c2eca47f36c84e64c40223fb3c0fdadbafa5d7e22f41e3a01862ce4a3ff'},indent=2)+'\n')
print('PASS: restored managed R1 wbig12, ten original-cycle rounds with zero errors')
