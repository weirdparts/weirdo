"""Verify retained timing-compaction evidence without hardware or a compiler."""

import gzip
import hashlib
import json
from pathlib import Path
import re

root = Path(__file__).resolve().parent


def read(name):
    return json.loads((root / name).read_text())


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def check_image(name, expected):
    data = (root / name).read_bytes()
    assert len(data) == 99944 and digest(root / name) == expected
    crc = 0xffffffff
    for byte in data[:-4]:
        crc ^= byte << 24
        for _ in range(8):
            crc = ((crc << 1) ^ (0x04c11db7 if crc & 0x80000000 else 0)) & 0xffffffff
    assert int.from_bytes(data[-4:], "big") == crc ^ 0xffffffff


control, timed = read("control/attempt.meta.json"), read("timed/attempt.meta.json")
assert control["command"] == timed["command"]
assert control["routing_feedback"] == timed["routing_feedback"]
for key in set(control["environment"]) | set(timed["environment"]):
    if key == "AGRV2K_TILE_COMPACT_TIMING":
        assert control["environment"][key] == "0" and timed["environment"][key] == "1"
    else:
        assert control["environment"][key] == timed["environment"][key]
assert gzip.decompress((root / "control/attempt.json.gz").read_bytes()) == gzip.decompress((root / "timed/attempt.json.gz").read_bytes())
for case, iterations in (("control", 484), ("timed", 487)):
    assert read(case + "/results.json")["returncode"] == 0
    text = (root / case / "pnr.log").read_text()
    assert f"router2: {iterations} iterations, 0 arch-fail arcs" in text
    assert "(FAIL at" not in text
    assert "0 unmapped" in (root / case / "bitgen.log").read_text()
text = (root / "timed/pnr.log").read_text()
assert "compaction timing cost 92814 -> 92790 weighted ps; 574 timing-worsening candidates rejected" in text
assert "tile compaction 129 -> 128 tiles, 8 accepted cluster moves" in text
assert "incremental compaction timing cost mismatch" not in text
assert "tile compaction 129 -> 127 tiles, 10 accepted cluster moves" in (root / "control/pnr.log").read_text()

accepted = "1855578d928b8489f36d696d12077b824474fbeaaa4b93d21c41e39a4c7fd6a8"
unchanged = "52363c2eca47f36c84e64c40223fb3c0fdadbafa5d7e22f41e3a01862ce4a3ff"
check_image("control/fabric.bin", "a2859387f6946a5874bf2b848aaa09252e66f604c57ab013065d6f52c9aebaef")
check_image("timed/fabric.bin", accepted)
check_image("hardware/wbig10n-seed7/fabric.bin", accepted)
check_image("wbig12/fabric.bin", unchanged)
for name in ("hardware/wbig10n-seed7/rounds.txt", "restore-wbig12-rounds.txt"):
    rows = re.findall(rb"round ([0-9a-f]{8}) ([0-9a-f]{8}) ([0-9a-f]{8}) ([0-9a-f]{8}) ([0-9a-f]{8})", (root / name).read_bytes())
    assert len(rows) == 10
    for i, (number, steps, actual, expected, bad) in enumerate(rows):
        assert int(number, 16) == i + 1 and int(steps, 16) == 1000
        assert actual == expected and int(bad, 16) == 0
assert digest(root / "hardware/wbig10n-seed7/firmware.bin") == read("hardware/wbig10n-seed7/results.json")["firmware_sha256"]
assert digest(root / "restore-firmware.bin") == read("restore-results.json")["firmware_sha256"]
assert read("restore-results.json")["fabric_sha256"] == unchanged
assert "132 passed; 0 failed; 5 ignored" in (root / "unit-v1.log").read_text()
assert "1239 passed; 0 failed; 0 ignored" in (root / "parity-v1.log").read_text()
goldens = (root / "goldens-v1.log").read_text()
assert "1 passed; 0 failed" in goldens and "7 passed; 0 failed" in goldens
assert "Finished `release` profile" in (root / "clippy-v1.log").read_text()
assert (root / "fmt.log").read_bytes() == b""
assert "48 page(s) built" in (root / "docs.log").read_text()
results = read("results.json")
assert digest(root / "source.patch") == results["source_patch_sha256"]
assert len(results["golden_images"]) == 7
for name, case in (("wbig10n", "wbig10n-seed7"), ("wbig12", "wbig12-qualified-seed3")):
    original = root.parent / "ag32-feedback-2026-12-10/corpus" / case / "top.v"
    assert (root / "inputs" / name / "top.v").read_bytes() == original.read_bytes()
for entry in read("manifest.json"):
    path = root / entry["file"]
    assert path.stat().st_size == entry["bytes"] and digest(path) == entry["sha256"], path
print("PASS: paired timing-compaction replay, incremental cost guard, strict image CRCs, two ten-round hardware checks, unchanged wbig12, 132 units, 1239 parity cases, seven goldens and artifact hashes")
