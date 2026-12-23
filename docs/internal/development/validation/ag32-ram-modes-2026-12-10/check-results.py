from pathlib import Path
import gzip, hashlib, json, re
root = Path(__file__).resolve().parent
for tag, label, expected in [('collision18', 'collision18', 27648), ('direct18', 'ram18', 13824)]:
    rows = re.findall((label+r' ([0-9a-f]{8}) ([0-9a-f]{8})').encode(), (root/tag/'rounds.txt').read_bytes())
    assert len(rows) == 10
    assert all(int(n,16) == expected and int(bad,16) == 0 for n,bad in rows)
rows = re.findall(rb'masked18 ([0-9a-f]{8}) ([0-9a-f]{8})', (root/'native-mask18/rounds.txt').read_bytes())
assert len(rows) == 1 and tuple(int(x,16) for x in rows[0]) == (55296, 28382)
rows = re.findall(rb'round ([0-9a-f]{8}) ([0-9a-f]{8}) ([0-9a-f]{8}) ([0-9a-f]{8}) ([0-9a-f]{8})', (root/'restore-wbig12-rounds.txt').read_bytes())
assert len(rows) == 10
assert all(int(step,16)==1000 and got==want and int(bad,16)==0 for _,step,got,want,bad in rows)
mapped = json.loads(gzip.decompress((root/'collision18/replay/seed4-run1-attempt02.json.gz').read_bytes()))['modules']['top']
brams = [c for c in mapped['cells'].values() if c['type']=='ALTA_BRAM9K']
assert len(brams) == 1
assert brams[0]['parameters']['PORTA_WIDTH'] == '00000'
assert brams[0]['connections']['DataOutA'] == mapped['netnames']['core_ram.q']['bits']
for tag in ['collision18','direct18','native-mask18']:
    data = (root/tag/'fabric.bin').read_bytes()
    assert len(data) == 99944
    crc = 0xffffffff
    for v in data[:-4]:
        crc ^= v << 24
        for _ in range(8): crc = ((crc << 1) ^ (0x04c11db7 if crc & 0x80000000 else 0)) & 0xffffffff
    assert int.from_bytes(data[-4:], 'big') == crc ^ 0xffffffff
for entry in json.loads((root/'manifest.json').read_text()):
    p = root/entry['file']
    assert p.stat().st_size == entry['bytes'] and hashlib.sha256(p.read_bytes()).hexdigest() == entry['sha256'], p
print('PASS: 414720 successful RAM comparisons, retained masked-write failure, three image CRCs and ten restored wbig12 rounds')
