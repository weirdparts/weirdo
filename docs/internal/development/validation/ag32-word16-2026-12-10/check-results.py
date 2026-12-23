from pathlib import Path
import gzip, hashlib, json, re

root=Path(__file__).resolve().parent
def sha(p): return hashlib.sha256(p.read_bytes()).hexdigest()
mapped=json.loads((root/'mapped-memory.json').read_text())
assert set(mapped)=={'cpu','cycle','cpu20','cycle20'}
for tag in ['cpu','cycle','negative','cpu20','cycle20']:
    p=root/tag;result=json.loads((p/'results.json').read_text())
    assert sha(p/'fabric.bin')==result['fabric_sha256']
    assert sha(p/'app.bin')==result['firmware_sha256']
    rows=re.findall(rb'(?:ram16|ram16cycle) ([0-9a-f]{8}) ([0-9a-f]{8})',(p/'rounds.txt').read_bytes())
    n=10 if tag.startswith('cpu') else 1 if tag=='negative' else 3
    count=12800 if tag.startswith('cpu') else 10000000
    bad=count if tag=='negative' else 0
    assert len(rows)==n and all(int(a,16)==count and int(b,16)==bad for a,b in rows)
    assert result['rounds']==[{'comparisons':count,'bad':bad}]*n
    request=json.loads((p/'request.json').read_text())
    assert request['sysclk_mhz']==(20 if tag.endswith('20') else 10)
    assert request['hse_mhz']==8 and request['device']=='AGRV2KQ32'
    if tag!='negative':
        m=mapped[tag];assert m['fabric_sha256']==result['fabric_sha256']
        assert m['physical_mode']=='x18' and m['logical_width']==m['live_output_bits']==16
        if tag.startswith('cpu'):assert m['distinct_input_bits']==16
        netlist=sorted((p/'replay').glob('*.json.gz'))[-1]
        mod=json.loads(gzip.decompress(netlist.read_bytes()))['modules']['top']
        ram,=[c for c in mod['cells'].values() if c['type']=='ALTA_BRAM9K']
        assert ram['parameters']['PORTA_WIDTH']=='00000'
        assert ram['attributes']['BEL']=='X13Y4_BRAM'
        assert ram['connections']['DataOutA'][:16]==mod['netnames']['core_ram.q']['bits']
        assert ram['connections']['ByteEnA']==['1','1']
    data=(p/'fabric.bin').read_bytes();assert len(data)==99944
    crc=0xffffffff
    for value in data[:-4]:
        crc^=value<<24
        for _ in range(8):crc=((crc<<1)^(0x04c11db7 if crc&0x80000000 else 0))&0xffffffff
    assert int.from_bytes(data[-4:],'big')==crc^0xffffffff
rows=re.findall(rb'round ([0-9a-f]{8}) ([0-9a-f]{8}) ([0-9a-f]{8}) ([0-9a-f]{8}) ([0-9a-f]{8})',(root/'wbig12-rounds.txt').read_bytes())
assert len(rows)==10
for i,row in enumerate(rows):
    rnd,steps,got,want,bad=[int(v,16) for v in row]
    assert rnd==i+1 and steps==1000 and got==want and bad==0
dense=json.loads((root/'wbig12-results.json').read_text())
released=root.parent/'ag32-masked-release-2026-12-10/wbig12'
assert sha(released/'fabric.bin')==dense['fabric_sha256']=='52363c2eca47f36c84e64c40223fb3c0fdadbafa5d7e22f41e3a01862ce4a3ff'
assert sha(released/'app.bin')==dense['firmware_sha256']
for e in json.loads((root/'manifest.json').read_text()):
    p=root/e['file'];assert p.stat().st_size==e['bytes'] and sha(p)==e['sha256'],p
print('PASS: 256000 CPU + 60000000 continuous comparisons at 10/20 MHz, negative control, native x18 geometry, five image CRCs and ten restored wbig12 rounds')
