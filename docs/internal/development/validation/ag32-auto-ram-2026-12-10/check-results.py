from pathlib import Path
import gzip, hashlib, json, re

root=Path(__file__).resolve().parent
image=root/'managed/fabric.bin'
assert hashlib.sha256(image.read_bytes()).hexdigest()=='9349cba3b72caebd808b350b3fe0ea99b44d7832a523f496aec009aeed3efebe'
data=image.read_bytes();assert len(data)==99944
crc=0xffffffff
for byte in data[:-4]:
    crc^=byte<<24
    for _ in range(8):crc=((crc<<1)^(0x04c11db7 if crc&0x80000000 else 0))&0xffffffff
assert int.from_bytes(data[-4:],'big')==crc^0xffffffff
rows=re.findall(rb'ram18 ([0-9a-f]{8}) ([0-9a-f]{8})',(root/'rounds.txt').read_bytes())
assert len(rows)==10 and all(int(n,16)==13824 and int(b,16)==0 for n,b in rows)
mapped=json.loads(gzip.decompress((root/'fixed/seed3-run1-attempt01.json.gz').read_bytes()))['modules']['top']
ram,=[c for c in mapped['cells'].values() if c['type']=='ALTA_BRAM9K']
assert 'BEL' not in ram['attributes'] and 'NEXTPNR_BEL' not in ram['attributes']
assert ram['connections']['DataOutA']==mapped['netnames']['core_ram.q']['bits']
assert 'X13Y4_BRAM' not in (root/'project/fabric/ram18.v').read_text()
assert 'placement failed' in (root/'baseline-release.log').read_text()
assert 'selected X13Y4_BRAM' in (root/'fixed/seed3-run1-attempt01.log').read_text()
for e in json.loads((root/'manifest.json').read_text()):
    p=root/e['file'];assert p.stat().st_size==e['bytes'] and hashlib.sha256(p.read_bytes()).hexdigest()==e['sha256'],p
print('PASS: unconstrained synthesis, exact direct-read image and CRC, 138240 comparisons, retained placement failure and artifact hashes')
