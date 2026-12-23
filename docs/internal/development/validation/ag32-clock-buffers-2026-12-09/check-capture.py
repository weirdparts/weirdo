from pathlib import Path
import csv,hashlib,json,sys
index=int(sys.argv[1]);root=Path('/tmp/ag32-clock-parity');p=root/f'capture{index}'/'digital.csv'
r=list(csv.reader(p.open()))[1:]
changes=[(float(b[0]),int(b[1]))for a,b in zip(r,r[1:])if a[1]!=b[1]]
assert len(changes)==1600,(index,len(changes))
record={'buffer':index,'stimulus_bytes':320,'stimulus_byte':85,'baud':115200,'transitions':len(changes),'csv_sha256':hashlib.sha256(p.read_bytes()).hexdigest(),'image_sha256':hashlib.sha256((root/f'buffer{index}-raw.bin').read_bytes()).hexdigest()}
(root/f'buffer{index}-result.json').write_text(json.dumps(record,indent=2)+'\n')
print('PASS:',index,1600,'expected output transitions')
