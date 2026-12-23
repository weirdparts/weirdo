"""Verify the retained experiment without hardware or a compiler."""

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


def check_image(path, expected):
    data = path.read_bytes()
    assert len(data) == 99944 and digest(path) == expected
    crc = 0xffffffff
    for byte in data[:-4]:
        crc ^= byte << 24
        for _ in range(8):
            crc = ((crc << 1) ^ (0x04c11db7 if crc & 0x80000000 else 0)) & 0xffffffff
    assert int.from_bytes(data[-4:], "big") == crc ^ 0xffffffff


control = read("control/attempt.meta.json")
spatial = read("spatial/attempt.meta.json")
assert control["command"] == spatial["command"]
assert control["routing_feedback"] == spatial["routing_feedback"]
for key in set(control["environment"]) | set(spatial["environment"]):
    if key == "AGRV2K_ROUTING_SPREAD":
        assert control["environment"][key] == "0" and spatial["environment"][key] == "1"
    else:
        assert control["environment"][key] == spatial["environment"][key]
assert gzip.decompress((root / "control/attempt.json.gz").read_bytes()) == gzip.decompress((root / "spatial/attempt.json.gz").read_bytes())
feedback = control["routing_feedback"]
assert feedback == read("control-live/route-heat.json")
assert feedback["eligible"] is False and feedback["overuse"] == 371
assert len(feedback["tile_overuse"]) == 112
assert sum(row[2] for row in feedback["tile_overuse"]) == 371
assert "routing_feedback" not in read("control-live/attempt.meta.json")
assert read("control-live/results.json")["matches_reconstructed_feedback"]
assert read("control/returncode.json")["returncode"] == 1
assert "router2 stalled" in (root / "control/pnr.log").read_text()
assert read("spatial/returncode.json")["returncode"] == 0
log = (root / "spatial/pnr.log").read_text()
assert "congestion spreading reserves 184 advisory slots across 100 tiles" in log
assert "router2: 484 iterations, 0 arch-fail arcs" in log
assert "(FAIL at" not in log
assert "0 unmapped" in (root / "spatial/bitgen.log").read_text()

accepted = "a2859387f6946a5874bf2b848aaa09252e66f604c57ab013065d6f52c9aebaef"
unchanged = "52363c2eca47f36c84e64c40223fb3c0fdadbafa5d7e22f41e3a01862ce4a3ff"
check_image(root / "spatial/fabric.bin", accepted)
check_image(root / "wbig12/fabric.bin", unchanged)
check_image(root / "hardware/wbig10n-seed7/fabric.bin", accepted)
for name in ("hardware/wbig10n-seed7/rounds.txt", "restore-wbig12-rounds.txt"):
    rows = re.findall(rb"round ([0-9a-f]{8}) ([0-9a-f]{8}) ([0-9a-f]{8}) ([0-9a-f]{8}) ([0-9a-f]{8})", (root / name).read_bytes())
    assert len(rows) == 10
    for i, (number, steps, actual, expected, bad) in enumerate(rows):
        assert int(number, 16) == i + 1 and int(steps, 16) == 1000
        assert actual == expected and int(bad, 16) == 0
assert digest(root / "hardware/wbig10n-seed7/firmware.bin") == read("hardware/wbig10n-seed7/results.json")["firmware_sha256"]
assert read("restore-results.json")["fabric_sha256"] == unchanged
assert digest(root / "restore-firmware.bin") == read("restore-results.json")["firmware_sha256"]
assert "131 passed; 0 failed; 5 ignored" in (root / "unit-v2.log").read_text()
full = (root / "regressions-v2.log").read_text()
assert "1 passed; 0 failed" in full and "7 passed; 0 failed" in full
assert "1232 passed; 4 failed" in full and "No space left on device" in full
retry = (root / "parity-storage-recheck.log").read_text()
assert "4 passed; 0 failed" in retry
outcomes = dict(re.findall(r"^test (\S+) \.\.\. (ok|FAILED)$", full, re.M))
outcomes.update(re.findall(r"^test (\S+) \.\.\. (ok|FAILED)$", retry, re.M))
assert len(outcomes) == 1244 and all(v == "ok" for v in outcomes.values())
assert "Finished `release` profile" in (root / "clippy-v2.log").read_text()
assert (root / "fmt.log").read_bytes() == b""
assert "48 page(s) built" in (root / "docs.log").read_text()
results = read("results.json")
assert digest(root / "source.patch") == results["source_patch_sha256"]
assert len(results["golden_images"]) == 7
for name, expected in results["inputs"].items():
    assert digest(root / name) == expected
for name, case in (("wbig10n", "wbig10n-seed7"), ("wbig12", "wbig12-qualified-seed3")):
    original = root.parent / "ag32-feedback-2026-12-10/corpus" / case / "top.v"
    assert (root / "inputs" / name / "top.v").read_bytes() == original.read_bytes()
for entry in read("manifest.json"):
    path = root / entry["file"]
    assert path.stat().st_size == entry["bytes"] and digest(path) == entry["sha256"], path
print("PASS: spatial/control/live feedback, strict image and CRC, both ten-round hardware checks, unchanged wbig12, 131 units, all 1236 parity cases, seven goldens and artifact hashes")
