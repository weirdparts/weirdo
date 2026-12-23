"""Check the retained placement audit without a device or compiler."""

import hashlib
import json
from pathlib import Path

root = Path(__file__).resolve().parent
repo = root.parents[4]
before = (root / "regression-before.log").read_text()
assert "disabled placement queried criticality" in before
assert "left: 517" in before and "test result: FAILED" in before
after = (root / "unit-after.log").read_text()
assert "heap_without_timing_ignores_criticality ... ok" in after
assert "130 passed; 0 failed; 5 ignored" in after
regressions = (root / "regressions-after.log").read_text()
for count in (7, 1236):
    assert f"{count} passed; 0 failed; 0 ignored" in regressions
assert "Finished `release` profile" in (root / "clippy.log").read_text()
assert (root / "fmt.log").read_bytes() == b""
assert "48 page(s) built" in (root / "docs.log").read_text()

results = json.loads((root / "results.json").read_text())
assert hashlib.sha256((root / "source.patch").read_bytes()).hexdigest() == results["source_patch_sha256"]
assert len(results["golden_images"]) == 7
for name, digest in results["golden_images"].items():
    fixture = repo / "crates/weird-agrv2k/tests/fixtures/fabric" / name
    assert digest == (fixture / "fabric.sha256").read_text().strip(), name
witness = root.parent / "ag32-feedback-2026-12-10/replay-check/pnr.log"
assert hashlib.sha256(witness.read_bytes()).hexdigest() == results["dense_log_sha256"]
text = witness.read_text()
assert "Running simulated annealing placer for refinement." in text
assert "timing cost = 27, wirelen = 8508" in text
assert "timing cost = 14, wirelen = 7003" in text

for entry in json.loads((root / "manifest.json").read_text()):
    path = root / entry["file"]
    assert path.stat().st_size == entry["bytes"], path
    assert hashlib.sha256(path.read_bytes()).hexdigest() == entry["sha256"], path
print("PASS: disabled-timing regression, 130 units, 1236 parity tests, seven unchanged images, retained refinement costs and artifact hashes")
