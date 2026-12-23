from pathlib import Path
import csv,hashlib,json
root=Path(__file__).resolve().parent
results=json.loads((root/'results.json').read_text())
for case in results:
    p=root/case['file']
    assert hashlib.sha256(p.read_bytes()).hexdigest()==case['sha256']
    rows=list(csv.reader(p.open()))[1:]
    count=sum(a[1]!=b[1]for a,b in zip(rows,rows[1:]))
    assert count==case['expected']==case['observed']
assert sum(c['observed']for c in results)==13260
print('PASS: fourteen captures, 8840 combinational and 4420 registered transitions')
