"""Check frozen release hashes, image CRCs, Logic edge counts and dense serial data."""
from pathlib import Path
import hashlib, json, csv, re

root = Path(__file__).resolve().parent
def sha(path): return hashlib.sha256(path.read_bytes()).hexdigest()

qualification = json.loads((root/'qualification.json').read_text())
assert len(qualification) == 4
for result in qualification.values():
    assert result['engine_recompiled'] and result['byte_identical_rebuild']
    assert result['capabilities']['pin_clock']['registered_enable_pin'] == 5
    for tag, expected in result['images'].items():
        assert sha(root/'corpus'/tag/'fabric.bin') == expected
published = json.loads((root/'published-verified.json').read_text())
assert len(published) == 8
for item in published:
    assert item['github_digest'] == 'sha256:'+item['local_sha256']
for result in qualification.values():
    item, = [p for p in published if p['name'] == result['archive']]
    assert item['local_sha256'] == result['archive_sha256']

images = list(root.glob('*/fabric.bin'))+list(root.glob('corpus/*/fabric.bin'))
assert len(images) == 6
for image in images:
    data = image.read_bytes()
    assert len(data) == 99944
    crc = 0xffffffff
    for value in data[:-4]:
        crc ^= value << 24
        for _ in range(8):
            crc = ((crc << 1) ^ 0x04c11db7 if crc & 0x80000000 else crc << 1) & 0xffffffff
    assert int.from_bytes(data[-4:], 'big') == crc ^ 0xffffffff, image

checks = 0
for tag in ['pin-clock', 'pin-gate']:
    for case in json.loads((root/'captures'/(tag+'-results.json')).read_text()):
        rows = list(csv.reader((root/'captures'/(tag+'-'+case['case'])/'digital.csv').open()))[1:]
        observed = sum(a[1] != b[1] for a,b in zip(rows, rows[1:]))
        assert observed == case['observed'] == case['expected'], (tag, case, observed)
        checks += 1
assert checks == 16
rows = re.findall(rb'round ([0-9a-f]{8}) ([0-9a-f]{8}) ([0-9a-f]{8}) ([0-9a-f]{8}) ([0-9a-f]{8})', (root/'wbig12-rounds.txt').read_bytes())
assert len(rows) == 10
for i,row in enumerate(rows):
    rnd, steps, got, expected, bad = [int(v,16) for v in row]
    assert rnd == i+1 and steps == 1000 and got == expected and bad == 0
dense = json.loads((root/'wbig12-results.json').read_text())
assert sha(root/'wbig12/fabric.bin') == dense['fabric_sha256'] == '52363c2eca47f36c84e64c40223fb3c0fdadbafa5d7e22f41e3a01862ce4a3ff'
assert sha(root/'wbig12/app.bin') == dense['firmware_sha256']
assert sha(root/'wbig12/top.v') == '4bc1bcfc7c6913f953eafe7d545aa767d647e3a6a2a44c2b2e2e965d1ac16652'
for entry in json.loads((root/'manifest.json').read_text()):
    path = root/entry['file']
    assert path.stat().st_size == entry['bytes'] and sha(path) == entry['sha256'], path
print('PASS: four reproduced host packages, eight published assets, six image CRCs, 16 captures and ten original-cycle wbig12 rounds')
