from pathlib import Path
import csv,hashlib,json
root=Path(__file__).resolve().parent
image=hashlib.sha256((root/'image.bin').read_bytes()).hexdigest()
cases=json.loads((root/'captures/results.json').read_text())
for case in cases:
 p=root/'captures'/case['file']
 assert hashlib.sha256(p.read_bytes()).hexdigest()==case['sha256']
 rows=list(csv.reader(p.open()))[1:]
 assert sum(a[1]!=b[1]for a,b in zip(rows,rows[1:]))==case['observed']==case['expected']
 assert case['image_sha256']==image
assert sum(case['observed']for case in cases)==8840
print('PASS: source-generated PIN21 clock, seven captures, 8840 transitions')
