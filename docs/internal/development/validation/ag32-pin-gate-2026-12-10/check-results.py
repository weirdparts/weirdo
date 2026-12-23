"""Offline capture, image CRC and retained-artifact verification."""
from pathlib import Path
import csv
import hashlib
import json

root = Path(__file__).resolve().parent
images = set()
for case in json.loads((root / 'results.json').read_text()):
    path = root / case['file']
    assert hashlib.sha256(path.read_bytes()).hexdigest() == case['csv_sha256'], path
    rows = list(csv.reader(path.open()))[1:]
    count = sum(a[1] != b[1] for a, b in zip(rows, rows[1:]))
    assert count == case['observed'] == case['expected'], (path, count)
    if 'image' in case:
        image = root / case['image']
        assert hashlib.sha256(image.read_bytes()).hexdigest() == case['image_sha256'], image
        images.add(image)
for path in images:
    raw = path.read_bytes()
    assert len(raw) == 99944, path
    crc = 0xffffffff
    for value in raw[:-4]:
        crc ^= value << 24
        for _ in range(8):
            crc = ((crc << 1) ^ 0x04c11db7 if crc & 0x80000000 else crc << 1) & 0xffffffff
    assert int.from_bytes(raw[-4:], 'big') == crc ^ 0xffffffff, path
for entry in json.loads((root / 'manifest.json').read_text()):
    path = root / entry['file']
    assert path.stat().st_size == entry['bytes'], path
    assert hashlib.sha256(path.read_bytes()).hexdigest() == entry['sha256'], path
print('PASS: 24 capture checks, four image CRCs and retained artifact hashes')
