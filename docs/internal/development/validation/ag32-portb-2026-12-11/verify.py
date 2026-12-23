"""Verify the board captures, recorded synthesis and image digests from this checkout."""
import gzip
import hashlib
import json
from pathlib import Path

here = Path(__file__).resolve().parent
root = here.parents[4]
fixture = root / "crates/weird-agrv2k/tests/fixtures/fabric/sdp18"
events = 512 * 27


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def counters(path, label):
    first, *values = path.read_bytes().split()
    assert first == label, path
    return [int(x, 16) for x in values]


def verify_restore(path):
    rows = path.read_text().splitlines()
    assert len(rows) == 10
    for i, row in enumerate(rows, 1):
        label, rnd, steps, actual, expected, errors = row.split()
        assert label == "round" and int(rnd, 16) == i and int(steps, 16) == 1000
        assert actual == expected and int(errors, 16) == 0


for design in ("native-10", "inferred-10", "native-20", "inferred-20",
               "archive-inferred-20", "previous-address-control"):
    case = here / design
    data = counters(case / "portb.uart", b"portb")
    previous, old = (events, 0) if design == "previous-address-control" else (0, events)
    assert data == [0x3ffff, 0, 0, 0, 0, previous, old, 0, 0, 0], (design, data)
    assert (case / "fabric.bin").stat().st_size == 99944
    request = json.loads((case / "request.json").read_text())
    assert request["device"] == "AGRV2KQ32" and request["hse_mhz"] == 8
    assert request["sysclk_mhz"] == (10 if design.endswith("-10") else 20)
    assert (case / "ram18.v").read_text().strip() in (case / "top.v").read_text()

record, = fixture.glob("synth-*.json.gz")
with gzip.open(record) as f:
    cells = json.load(f)["modules"]["top"]["cells"].values()
ram, = (c for c in cells if c["type"] == "ALTA_BRAM9K")
clock, = (c["connections"]["CLK"] for c in cells if c["type"] == "MCU_BUS_CLOCK")
assert ram["attributes"]["BEL"] == "X13Y4_BRAM"
ports = ram["connections"]
assert ports["Clk0"] == ports["Clk1"] == clock
assert ports["WeA"] == ["0"] and isinstance(ports["WeB"][0], int)
assert ports["ByteEnB"] == ["1", "1"] and ports["ReA"] == ["1"] and ports["ReB"] == ["0"]
assert len(set(ports["DataInB"])) == len(set(ports["DataOutA"])) == 18
assert len(set(ports["AddressA"][4:]) | set(ports["AddressB"][4:])) == 18
assert (fixture / "fabric.sha256").read_text().strip() == digest(here / "inferred-20/fabric.bin")

for name in ("10", "20", "control-20"):
    case = here / ("two-writes-" + name)
    expected_a_errors = events if name == "control-20" else 0
    assert counters(case / "dual.uart", b"dual") == [0, 0, events, 0, 0, expected_a_errors, 0]
    assert (case / "fabric.bin").stat().st_size == 99944

for path in here.glob("*-restore.uart"):
    verify_restore(path)
for file, expected in json.loads((here / "sha256.json").read_text()).items():
    assert digest(here / file) == expected, file
print("PASS: Port B writes, A readback, collision snapshots, native mapping and wbig12 restoration")
