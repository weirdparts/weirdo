"""Verify retained RAM policy evidence without a compiler or attached board."""

import hashlib
import json
from pathlib import Path
import re

root = Path(__file__).resolve().parent


def read(name):
    return json.loads((root / name).read_text())


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def image(path):
    data = path.read_bytes()
    assert len(data) == 99944, path
    crc = 0xffffffff
    for byte in data[:-4]:
        crc ^= byte << 24
        for _ in range(8):
            crc = ((crc << 1) ^ (0x04c11db7 if crc & 0x80000000 else 0)) & 0xffffffff
    assert int.from_bytes(data[-4:], "big") == crc ^ 0xffffffff, path


for name, policy, rounds, errors in [
    ("old", 0, 10, 0), ("new", 1, 1, 13824), ("hold", 2, 1, 13824),
    ("fixed-new", 1, 10, 0), ("fixed-hold", 2, 10, 0),
]:
    case = root / "cases" / name
    rows = re.findall(rb"policy18 ((?:[0-9a-f]{8} ){5}[0-9a-f]{8})", (case / "rounds.txt").read_bytes())
    assert len(rows) == rounds, (name, len(rows))
    for row in rows:
        assert [int(x, 16) for x in row.split()] == [policy, 55296, 0, 0, errors, 0], (name, row)
    assert read(f"cases/{name}/results.json")["passed"] == (errors == 0)

for name, policy, rounds, errors in [
    ("cycle-old", 0, 3, 0), ("cycle-new", 1, 3, 0),
    ("cycle-hold", 2, 3, 0), ("cycle-negative", 1, 1, 10000000),
]:
    case = root / "cases" / name
    rows = re.findall(rb"policycycle ([0-9a-f]{8}) ([0-9a-f]{8}) ([0-9a-f]{8})", (case / "rounds.txt").read_bytes())
    assert len(rows) == rounds, name
    for row in rows:
        assert [int(x, 16) for x in row] == [policy, 10000000, errors], (name, row)

for case in (root / "cases").iterdir():
    image(case / "fabric.bin")
    info = read(f"cases/{case.name}/digests.json")
    assert digest(case / "fabric.bin") == info["fabric_sha256"]
    assert digest(case / "app.bin") == info["firmware_sha256"]
for old, fixed in [("new", "fixed-new"), ("hold", "fixed-hold")]:
    assert (root / "cases" / old / "app.bin").read_bytes() == (root / "cases" / fixed / "app.bin").read_bytes()
    assert (root / "cases" / old / "project/src/main.rs").read_bytes() == (root / "cases" / fixed / "project/src/main.rs").read_bytes()
    assert (root / "cases" / old / "project/fabric/ram18.v").read_bytes() == (root / "cases" / fixed / "project/fabric/ram18.v").read_bytes()

for directory, fixed in [("formal", False), ("formal-source", True)]:
    cases = read(directory + "/results.json")["cases"]
    assert len(cases) == 6
    assert {(r["port"], r["mode"]) for r in cases} == {(p, m) for p in ["A", "B"] for m in ["OLD", "NEW", "NO_CHANGE"]}
    for r in cases:
        assert r["steps"] == 8 and r["passed"] == (fixed or r["mode"] == "OLD")

for name, count in [("direct18", 13824), ("word16", 12800), ("native-full-word", 13824)]:
    case = root / "legacy" / name
    image(case / "fabric.bin")
    rows = re.findall(rb"ram(?:18|16) ([0-9a-f]{8}) ([0-9a-f]{8})", (case / "rounds.txt").read_bytes())
    assert len(rows) == 10, name
    assert all([int(x, 16) for x in row] == [count, 0] for row in rows)
    info = read("legacy/" + name + "/results.json")
    assert digest(case / "firmware.bin") == info["firmware_sha256"]
    assert digest(case / "fabric.bin") == info["fabric_sha256"]

scope = root / "legacy/scope"
image(scope / "fabric.bin")
info = read("legacy/scope/results.json")
assert digest(scope / "fabric.bin") == info["fabric_sha256"]
assert digest(scope / "firmware.bin") == info["firmware_sha256"]
rows = re.findall(rb"scopecheck ([0-9a-f]{8}) ([0-9a-f]{8}) ([0-9a-f]{8}) ([0-9a-f]+)", (scope / "rounds.txt").read_bytes())
assert len(rows) == 20
for i, (stride, count, trigger, data) in enumerate(rows):
    stride, count, trigger = [int(x, 16) for x in [stride, count, trigger]]
    assert stride == (1 if i < 10 else 3) and count == 512 and trigger == 211
    samples = bytes.fromhex(data.decode())
    assert len(samples) == 512 and set(samples) <= {0, 1}
    assert samples[:211] == bytes(211) and samples[211] == 1
    tail = samples[-128:]
    def matches(duty):
        return any(all(v == int((phase + n * stride) % 10 < duty) for n, v in enumerate(tail)) for phase in range(10))
    assert matches(3) and not matches(4)

before, after = read("golden-images-before.json"), read("golden-images-qualified.json")
assert len(before) == 7 and len(after) == 9
assert {n for n in before if before[n] != after[n]} == {"direct18", "word16"}
for fixture, case in [("writefirst18", "cases/fixed-new"), ("hold18", "cases/fixed-hold"), ("direct18", "legacy/direct18"), ("word16", "legacy/word16")]:
    assert digest(root / case / "fabric.bin") == after[fixture]
assert "132 passed; 0 failed; 5 ignored" in (root / "unit-r2.log").read_text()
assert "1239 passed; 0 failed" in (root / "parity-r2-final.log").read_text()
assert "9 passed; 0 failed" in (root / "goldens-r2-real.log").read_text()
for entry in read("manifest.json"):
    path = root / entry["file"]
    assert path.stat().st_size == entry["bytes"] and digest(path) == entry["sha256"], path
print("PASS: policy CPU/cycle positives and negative controls, six paired bounded-model checks, four legacy requalifications, nine golden images and artifact digests")
