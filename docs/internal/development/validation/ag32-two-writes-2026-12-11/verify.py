"""Verify two-write hardware counters, mapping and the recorded image hashes."""
from pathlib import Path
import gzip
import hashlib
import json

here = Path(__file__).resolve().parent
fixtures = here.parents[4] / "crates/weird-agrv2k/tests/fixtures/fabric"
events = 512 * 27
expected_runs = {
    "priority-10", "priority-20", "priority-a-last-20",
    "package-only-10", "package-only-20", "package-only-a-last-10", "package-only-a-last-20",
}
assert {p.parent.name for p in here.glob("*/dual.uart")} == expected_runs
for name in sorted(expected_runs):
    case = here / name
    label, *fields = (case / "dual.uart").read_bytes().split()
    counts = [int(x, 16) for x in fields]
    a_last = "a-last" in name
    assert label == b"dual" and counts == [
        0, 0, events, 0, 0, 0, 0, 0, 0, 0, 0,
        0 if a_last else events, events if a_last else 0, 0,
    ], (case, counts)
    request = json.loads((case / "request.json").read_text())
    assert request["device"] == "AGRV2KQ32" and request["hse_mhz"] == 8
    assert request["sysclk_mhz"] == int(name.split("-")[-1])
    rtl = (case / "ram18.v").read_text().strip()
    assert rtl in (case / "top.v").read_text()
    assert (rtl.index("words[ra] <=") > rtl.index("words[addr] <=")) == a_last

for profile, case in [("twowrite18", "priority-20"), ("twowrite18-reverse", "priority-a-last-20")]:
    fixture = fixtures / profile
    assert (here / case / "fabric.bin").stat().st_size == 99944
    digest = hashlib.sha256((here / case / "fabric.bin").read_bytes()).hexdigest()
    assert digest == (fixture / "fabric.sha256").read_text().strip(), profile
    record, = fixture.glob("synth-*.json.gz")
    with gzip.open(record) as f:
        cells = json.load(f)["modules"]["top"]["cells"].values()
    ram, = [c for c in cells if c["type"] == "ALTA_BRAM9K"]
    clock, = [c["connections"]["CLK"] for c in cells if c["type"] == "MCU_BUS_CLOCK"]
    assert ram["attributes"]["BEL"] == "X13Y4_BRAM"
    assert int(ram["attributes"]["agrv2k_common_clock_x18"], 2) == 1
    ports = ram["connections"]
    assert ports["Clk0"] == ports["Clk1"] == clock
    assert len(set(ports["DataInA"] + ports["DataInB"])) == 36
    assert len(set(ports["AddressA"][4:] + ports["AddressB"][4:])) == 18
    assert all(isinstance(ports[pin][0], int) for pin in ("WeA", "WeB"))
    assert ports["WeA"] != ports["WeB"]
    assert ports["ByteEnA"] == ports["ByteEnB"] == ["1", "1"]

for path in [here / "source-restore.uart", here / "archive-restore.uart"]:
    rows = path.read_text().splitlines()
    assert len(rows) == 10
    for n, row in enumerate(rows, 1):
        tag, index, steps, actual, expected, bad = row.split()
        assert tag == "round" and int(index, 16) == n and int(steps, 16) == 1000
        assert actual == expected and int(bad, 16) == 0
for file, expected in json.loads((here / "sha256.json").read_text()).items():
    assert hashlib.sha256((here / file).read_bytes()).hexdigest() == expected, file
print("PASS: both write orders, both stored words, old-word snapshots, native mapping and restores")
