"""Check the raw lane dumps, read-edge captures, netlist and restores offline."""
import gzip
import hashlib
import json
from pathlib import Path

here = Path(__file__).resolve().parent
fixture = here.parents[4] / "crates/weird-agrv2k/tests/fixtures/fabric/sdpmask18"
events = 27 * 512 * 4


def row(path, label):
    tag, *values = path.read_bytes().split()
    assert tag == label, path
    return [int(x, 16) for x in values]


cases = {f"masks-{kind}-{rate}" for kind in ("native", "inferred", "collisionnative", "collisioninferred")
         for rate in (10, 20)}
cases.update({"masks-swapped-20", "final-masks-collisioninferred-10", "final-masks-collisioninferred-20"})
assert {p.parent.name for p in here.glob("*/stress.uart")} == cases
for name in sorted(cases):
    case = here / name
    swapped = name == "masks-swapped-20"
    assert row(case / "stress.uart", b"masked18") == [events, events // 2 if swapped else 0]
    for rotation in range(4):
        words = row(case / f"lanes-{rotation}.uart", b"words")
        assert len(words) == 512
        for a, word in enumerate(words):
            lane = (a + rotation) % 4
            bits = (0, 0x3fe00, 0x1ff, 0x3ffff)[lane] if swapped else (0, 0x1ff, 0x3fe00, 0x3ffff)[lane]
            expected = ((0x20000 + a) & ~bits) | (~(0x15555 ^ (a * 0x135)) & bits)
            assert word == expected, (name, rotation, a, word, expected)
    if "collision" in name:
        assert row(case / "collision.uart", b"collisions") == [events, 0, 0, 0]
    request = json.loads((case / "request.json").read_text())
    assert request["device"] == "AGRV2KQ32" and request["hse_mhz"] == 8
    assert request["sysclk_mhz"] == int(name.split("-")[-1])
    assert (case / "ram18.v").read_text().strip() in (case / "top.v").read_text()
    assert (case / "fabric.bin").stat().st_size == 99944

record, = fixture.glob("synth-*.json.gz")
with gzip.open(record) as f:
    cells = json.load(f)["modules"]["top"]["cells"].values()
ram, = [c for c in cells if c["type"] == "ALTA_BRAM9K"]
clock, = [c["connections"]["CLK"] for c in cells if c["type"] == "MCU_BUS_CLOCK"]
ports = ram["connections"]
assert ram["attributes"]["BEL"] == "X13Y4_BRAM"
assert ports["Clk0"] == ports["Clk1"] == clock and ports["WeA"] == ["0"]
assert len(set(ports["AddressA"][4:] + ports["AddressB"][4:])) == 18
assert len(set(ports["DataInB"])) == len(set(ports["DataOutA"])) == 18
assert len(set(ports["ByteEnB"])) == 2 and all(isinstance(bit, int) for bit in ports["ByteEnB"])
assert hashlib.sha256((here / "masks-inferred-20/fabric.bin").read_bytes()).hexdigest() == (fixture / "fabric.sha256").read_text().strip()

for filename in ("masks-source-restore.uart", "masks-cycle-restore.uart", "final-restore.uart"):
    rows = (here / filename).read_text().splitlines()
    assert len(rows) == 10
    for i, line in enumerate(rows, 1):
        tag, n, steps, actual, expected, bad = line.split()
        assert tag == "round" and int(n, 16) == i and int(steps, 16) == 1000 and actual == expected and int(bad, 16) == 0
for name, expected in json.loads((here / "sha256.json").read_text()).items():
    assert hashlib.sha256((here / name).read_bytes()).hexdigest() == expected, name
print("PASS: both physical B mask lanes, four rotations, old-word reads, swapped-lane control, restores and hashes")
