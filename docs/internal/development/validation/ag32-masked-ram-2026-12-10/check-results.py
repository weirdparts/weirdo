from pathlib import Path
import gzip
import hashlib
import json
import re

root = Path(__file__).resolve().parent
for tag in ["native", "inferred"]:
    rows = re.findall(rb'masked18 ([0-9a-f]{8}) ([0-9a-f]{8})', (root/tag/"rounds.txt").read_bytes())
    assert len(rows) == 10
    assert all(int(count,16) == 55296 and int(bad,16) == 0 for count,bad in rows)
    data = (root/tag/"fabric.bin").read_bytes()
    assert len(data) == 99944
    crc = 0xffffffff
    for value in data[:-4]:
        crc ^= value << 24
        for _ in range(8): crc = ((crc << 1) ^ (0x04c11db7 if crc & 0x80000000 else 0)) & 0xffffffff
    assert int.from_bytes(data[-4:],"big") == crc ^ 0xffffffff
mapped = json.loads(gzip.decompress((root/"replay/accepted/seed1-run1-attempt01.json.gz").read_bytes()))["modules"]["top"]
ram, = [c for c in mapped["cells"].values() if c["type"] == "ALTA_BRAM9K"]
assert ram["parameters"]["PORTA_WIDTH"] == "00000"
assert ram["attributes"]["BEL"] == "X13Y4_BRAM"
assert len(set(ram["connections"]["DataInA"])) == 18
assert len(set(ram["connections"]["DataOutA"])) == 18
assert all(isinstance(bit,int) for bit in ram["connections"]["ByteEnA"])
for entry in json.loads((root/"manifest.json").read_text()):
    p = root/entry["file"]
    assert p.stat().st_size == entry["bytes"] and hashlib.sha256(p.read_bytes()).hexdigest() == entry["sha256"],p
print("PASS: 1105920 masked-write comparisons, two image CRCs, native x18 geometry and retained hashes")
