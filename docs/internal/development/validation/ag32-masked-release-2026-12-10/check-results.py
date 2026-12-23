from pathlib import Path
import hashlib, json, re

root=Path(__file__).resolve().parent
def sha(p): return hashlib.sha256(p.read_bytes()).hexdigest()
qualification=json.loads((root/'qualification.json').read_text())
assert len(qualification)==4
published=json.loads((root/'published-verified.json').read_text())
assert len(published)==8
for p in published:
    assert p['github_digest']=='sha256:'+p['sha256']
for result in qualification.values():
    assert result['engine_recompiled'] and result['byte_identical_rebuild']
    asset,=[p for p in published if p['name']==result['archive']]
    assert asset['sha256']==result['archive_sha256']
    for tag,expected in result['images'].items():
        assert sha(root/'corpus'/tag/'fabric.bin')==expected
for tag,count,rounds in [('masked',55296,10),('stream',10000000,3)]:
    p=root/'hardware'/tag
    raw,=p.glob('*rounds.txt')
    pattern=rb'(?:masked18|stream18) ([0-9a-f]{8}) ([0-9a-f]{8})'
    rows=re.findall(pattern,raw.read_bytes());assert len(rows)==rounds
    assert all(int(a,16)==count and int(b,16)==0 for a,b in rows)
negative=re.findall(rb'stream18 ([0-9a-f]{8}) ([0-9a-f]{8})',(root/'negative/stream-negative-round.txt').read_bytes())
assert len(negative)==1 and all(int(v,16)==10000000 for v in negative[0])
rows=re.findall(rb'round ([0-9a-f]{8}) ([0-9a-f]{8}) ([0-9a-f]{8}) ([0-9a-f]{8}) ([0-9a-f]{8})',(root/'wbig12-rounds.txt').read_bytes())
assert len(rows)==10
for i,row in enumerate(rows):
    rnd,steps,got,expected,bad=[int(v,16) for v in row]
    assert rnd==i+1 and steps==1000 and got==expected and bad==0
dense=json.loads((root/'wbig12-results.json').read_text())
assert sha(root/'wbig12/app.bin')==dense['firmware_sha256']
assert sha(root/'wbig12/fabric.bin')==dense['fabric_sha256']=='52363c2eca47f36c84e64c40223fb3c0fdadbafa5d7e22f41e3a01862ce4a3ff'
assert sha(root/'wbig12/top.v')=='4bc1bcfc7c6913f953eafe7d545aa767d647e3a6a2a44c2b2e2e965d1ac16652'
assert sha(root/'masked/fabric.bin')=='013231daa25b78175eb098d1f5269e8e1ca115b40d12d397c8986d8934dce9a7'
assert sha(root/'stream/fabric.bin')=='09c4205b074f4b182483ca305ea9e869880ae2f895b20ad8c5a90b515665436d'
images=list(root.glob('*/fabric.bin'))+list(root.glob('corpus/*/fabric.bin'))
for p in images:
    data=p.read_bytes();assert len(data)==99944
    crc=0xffffffff
    for value in data[:-4]:
        crc^=value<<24
        for _ in range(8): crc=((crc<<1)^(0x04c11db7 if crc&0x80000000 else 0))&0xffffffff
    assert int.from_bytes(data[-4:],'big')==crc^0xffffffff,p
sdk=json.loads((root/'sdk-verified.json').read_text())
assert set(sdk)=={'masked','stream','wbig12'}
assert all(v['files']==len(v['files_sha256'])==761 and not v['mismatches'] for v in sdk.values())
for entry in json.loads((root/'manifest.json').read_text()):
    p=root/entry['file'];assert p.stat().st_size==entry['bytes'] and sha(p)==entry['sha256'],p
print('PASS: four packages, eight published assets, five reference images, 552960 masked + 30000000 stream checks, negative control and ten original-cycle wbig12 rounds')
