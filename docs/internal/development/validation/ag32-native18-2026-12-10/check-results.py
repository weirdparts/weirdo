"""Offline verification for the retained native x18 probes."""
from pathlib import Path
import hashlib,json,re
root=Path(__file__).resolve().parent
summary=json.loads((root/'results.json').read_text())
for name,expected_requests,expected_total,marker in [('shared',10,138240,b'ram18 '),('cycle',3,30001077,b'ram18cycle ')]:
 case=summary[name];dest=root/name
 rows=re.findall(marker+rb'([0-9a-f]{8}) ([0-9a-f]{8})',(dest/'results.log').read_bytes())
 assert len(rows)==expected_requests
 counts=[{'comparisons':int(n,16),'bad':int(b,16)} for n,b in rows]
 assert counts==json.loads((dest/'results.json').read_text())
 assert sum(r['comparisons'] for r in counts)==expected_total and all(r['bad']==0 for r in counts)
 proof=json.loads((dest/'mapped-memory.json').read_text())
 assert proof['parameters']['PORTA_WIDTH']=='00000'
 assert proof['ports']['DataInA']['width']==proof['ports']['DataOutA']['width']==18
 assert proof['ports']['DataOutA']['distinct_bits']==18
 if name=='shared':assert proof['ports']['DataInA']['distinct_bits']==18
 for file,key in [('fabric.bin','fabric_sha256'),('firmware.bin','firmware_sha256')]:
  assert hashlib.sha256((dest/file).read_bytes()).hexdigest()==case[key]
 raw=(dest/'fabric.bin').read_bytes();assert len(raw)==99944
 crc=0xffffffff
 for value in raw[:-4]:
  crc^=value<<24
  for _ in range(8):crc=((crc<<1)^0x04c11db7 if crc&0x80000000 else crc<<1)&0xffffffff
 assert int.from_bytes(raw[-4:],'big')==crc^0xffffffff
for row in json.loads((root/'manifest.json').read_text()):
 path=root/row['file'];assert path.stat().st_size==row['bytes'] and hashlib.sha256(path.read_bytes()).hexdigest()==row['sha256'],path
print('PASS: 138240 independent word checks, 30001077 one-cycle read checks, image CRCs and artifacts')
