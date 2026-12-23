from pathlib import Path
import hashlib
import json

root = Path(__file__).resolve().parent
for iteration in range(3):
    for phase in ("startup", "written"):
        label, *words = (root / f"{phase}-{iteration}.uart").read_bytes().split()
        assert label == b"words" and len(words) == 512
        for address, word in enumerate(words):
            expected = 0 if phase == "startup" else 0x20000 + address
            assert int(word, 16) == expected, (iteration, phase, address, word)

rounds = (root / "restore.uart").read_bytes().splitlines()
assert len(rounds) == 10
for index, row in enumerate(rounds, start=1):
    label, number, steps, crc, expected_crc, bad = row.split()
    assert label == b"round" and int(number, 16) == index
    assert int(steps, 16) == 1000 and crc == expected_crc and int(bad, 16) == 0
assert "initialized BRAM Port-A width code 0 is unqualified" in (root / "pattern/seed-1/build.log").read_text()
for name, expected in json.loads((root / "hashes.json").read_text()).items():
    assert hashlib.sha256((root / name).read_bytes()).hexdigest() == expected, name
print("Verified three complete startup and write/readback dumps and ten restoration rounds")
