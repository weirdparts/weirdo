from pathlib import Path
import hashlib
import json
import re

root = Path(__file__).resolve().parent
summary = json.loads((root / 'results.json').read_text())
for name, prefix, filename, expected in [
    ('shared', 'ram16', 'shared-board-results.json', 128000),
    ('cycle', 'ram16cycle', 'cycle-board-results.json', 30001068),
]:
    total = 0
    for line in json.loads((root / name / filename).read_text()):
        match = re.search(prefix + r' ([0-9a-f]{8}) ([0-9a-f]{8})', line)
        assert match and int(match[2], 16) == 0, (name, line)
        count = int(match[1], 16)
        assert count == 12800 if name == 'shared' else count >= 10000000
        total += count
    assert total == expected == summary[name + '_comparisons']
    image = root / name / 'fabric.bin'
    assert len(image.read_bytes()) == 99944
    assert hashlib.sha256(image.read_bytes()).hexdigest() == summary['image_sha256'][name]
    log = (root / name / 'build.log').read_text()
    assert 'qualified two-array Q32 byte RAM' in log
    assert '0 unmapped' in log and '0 predicted' in log
    request = json.loads((root / name / 'request.json').read_text())
    assert request['device'] == 'AGRV2KQ32' and request['sysclk_mhz'] == 10
    print(name, total, 'comparisons, zero errors')
for name, expected in json.loads((root / 'manifest.json').read_text()).items():
    assert hashlib.sha256((root / name).read_bytes()).hexdigest() == expected, name
print('PASS: bounded 512x16 composition and one-cycle readout')
