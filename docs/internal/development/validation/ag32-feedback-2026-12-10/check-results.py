"""Verify final paired builds, firmware results, replay and artifact hashes."""
from pathlib import Path
import hashlib,json,re
root=Path(__file__).resolve().parent
records=json.loads((root/'results.json').read_text());assert len(records)==8
by={(r['engine'],r['design']):r for r in records};assert len(by)==8
for (engine,design),record in by.items():
 assert record['returncode']==0 and all(v['status']=='PASS' for v in record['clocks'].values())
 assert hashlib.sha256((root/engine/design/'fabric.bin').read_bytes()).hexdigest()==record['image_sha256']
 for f,sha in record['inputs_sha256'].items():assert hashlib.sha256((root/'corpus'/design/f).read_bytes()).hexdigest()==sha
for name in ['wbig10n-seed7','wbig12-qualified-seed3']:assert by['baseline',name]['image_sha256']==by['candidate',name]['image_sha256']
for tag in ['wbig10n-seed3','wbig10n-seed4','wbig10n-seed7','wbig12']:
 dest=root/'hardware'/tag;result=json.loads((dest/'results.json').read_text());rows=re.findall(rb'round ([0-9a-f]{8}) ([0-9a-f]{8}) ([0-9a-f]{8}) ([0-9a-f]{8}) ([0-9a-f]{8})',(dest/'rounds.txt').read_bytes())
 assert len(rows)==result['rounds']==10
 for i,(n,steps,got,expected,bad) in enumerate(rows):assert int(n,16)==i+1 and int(steps,16)==1000 and got==expected and int(bad,16)==0
 design=tag if tag!='wbig12' else 'wbig12-qualified-seed3';assert result['fabric_sha256']==by['candidate',design]['image_sha256']
 for f,key in [('fabric.bin','fabric_sha256'),('firmware.bin','firmware_sha256')]:assert hashlib.sha256((dest/f).read_bytes()).hexdigest()==result[key]
replay=json.loads((root/'replay-check/results.json').read_text());assert replay['metadata_unchanged'] and replay['matches_accepted_image'] and replay['fabric_sha256']==by['candidate','wbig10n-seed3']['image_sha256']
for entry in json.loads((root/'manifest.json').read_text()):
 p=root/entry['file'];assert p.stat().st_size==entry['bytes'] and hashlib.sha256(p.read_bytes()).hexdigest()==entry['sha256'],p
print('PASS: eight completed builds, four ten-round hardware checks, replay and artifact hashes')
