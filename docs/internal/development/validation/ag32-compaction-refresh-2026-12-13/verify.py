"""Check the paired placement outcomes and recompute the hardware round checks."""
import hashlib
import json
from pathlib import Path

root = Path(__file__).resolve().parent


def check_rounds(path):
    lines = path.read_bytes().splitlines()
    assert len(lines) == 10, path
    for i, line in enumerate(lines, 1):
        tag, seq, steps, actual, expected, errors = line.split()
        assert tag == b"round" and int(seq, 16) == i and int(steps, 16) == 1000, path
        assert actual == expected and int(errors, 16) == 0, path


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


for suffix, accepted, changed, rejected, outcome in [
    ("", 8, 1, 574, "routed"),
    ("-seed3", 9, 1, 164, "routed"),
    ("-twelve", 2, 1, 237, "routed"),
    ("-seed4", 8, 0, 38, "timeout"),
    ("-feedback4", 9, 2, 359, "stalled"),
]:
    fixed = root / f"fixed{suffix}"
    timed = root / f"timed{suffix}"
    for case in (fixed, timed):
        result = json.loads((case / "results.json").read_text())
        log = (case / "pnr.log").read_text()
        assert f"{accepted} accepted cluster moves" in log, case
        if case == timed:
            assert f"{accepted} compaction criticality refreshes ({changed} changed weights)" in log, case
            assert f"{rejected} timing-worsening candidates rejected" in log, case
        else:
            assert "fixed criticalities" in log, case
        if outcome == "routed":
            assert result["returncode"] == 0 and digest(case / "fabric.bin") == result["fabric_sha256"], case
        elif outcome == "timeout":
            assert result == {"timeout_seconds": 240}, case
        else:
            assert result["returncode"] == 1 and "router2 stalled" in log and "X14Y3_IMUX35" in log, case
    if outcome == "routed":
        assert (fixed / "fabric.bin").read_bytes() == (timed / "fabric.bin").read_bytes()
        check_rounds(timed / "rounds.uart")

assert digest(root / "wbig12/fabric.bin") == "52363c2eca47f36c84e64c40223fb3c0fdadbafa5d7e22f41e3a01862ce4a3ff"
check_rounds(root / "dense-restore.uart")
normal = root / "normal-seed4"
qualified = root.parent / "ag32-feedback-2026-12-10/candidate/wbig10n-seed4/fabric.bin"
assert (normal / "fabric.bin").read_bytes() == qualified.read_bytes()
log = (normal / "build.log").read_text()
assert log.count("[build] place&route") == 2 and "PASS at 10.00 MHz" in log
assert "Fabric built with placement seed 4" in (normal / "result.log").read_text()
check_rounds(normal / "rounds.uart")
check_rounds(normal / "restore.uart")

auto = root / "auto-single"
forced = root / "reroute-critical"
assert (auto / "fabric.bin").read_bytes() == (forced / "fabric.bin").read_bytes()
assert digest(auto / "fabric.bin") == json.loads((forced / "results.json").read_text())["fabric_sha256"]
for case in (auto, forced):
    log = (case / "pnr.log").read_text()
    assert "Running router1 to check that route is legal" in log and "Routing complete" in log
    assert "18.08 MHz (PASS at 10.00 MHz)" in log
    check_rounds(case / "rounds.uart")
auto_log = (auto / "pnr.log").read_text()
assert auto_log.count("retrying single-wire stall after 682 iterations") == 1
assert "router2: 1211 iterations, 0 arch-fail arcs" in auto_log
assert "NPR_FORCED_MAX_CRIT" not in json.loads((auto / "attempt.meta.json").read_text())["environment"]
for case in ("narrow-ripup", "seed4-reroute-critical"):
    result = json.loads((root / case / "results.json").read_text())
    assert result["returncode"] == 1 and "router2 stalled" in (root / case / "pnr.log").read_text()
check_rounds(auto / "restore.uart")
final = root / "packaged-retry4"
assert (final / "fabric.bin").read_bytes() == (normal / "fabric.bin").read_bytes()
assert (final / "build.log").read_text().count("[build] place&route") == 2
assert "Fabric built with placement seed 4" in (final / "result.log").read_text()
assert "PASS: archive" in (final / "archive-smoke.log").read_text()
check_rounds(final / "rounds.uart")
check_rounds(final / "restore.uart")
print("Verified five paired placement replays, both packaged seed-4 runs, the single-wire recovery and the wbig12 restores.")
