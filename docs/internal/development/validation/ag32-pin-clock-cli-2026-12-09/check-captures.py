from pathlib import Path
import csv, hashlib, json
root=Path(__file__).resolve().parent
expected={'55':1600,'aa':1280,'00':320,'ff':320,'slow55':320,'fast55':5000,'idle':0}
results=[]
for name,want in expected.items():
 p=root/'captures'/name/'digital.csv'
 rows=list(csv.reader(p.open()))[1:]
 n=sum(a[1]!=b[1] for a,b in zip(rows,rows[1:]))
 assert n==want,(name,n,want)
 results.append({'name':name,'expected':want,'observed':n,'sha256':hashlib.sha256(p.read_bytes()).hexdigest()})
assert results==json.loads((root/'captures/results.json').read_text())
assert hashlib.sha256((root/'fabric.bin').read_bytes()).hexdigest()=='8c12c39d093f38c96493135e0a6a9cc6bb018086d5911febde77785b8e252691'
print('PASS: normal CLI PIN21 clock, 8840 expected transitions, zero mismatches')
