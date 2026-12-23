"""Check archived route owners, pad bits and Supra final locations using the Python standard library."""
import csv
import gzip
import hashlib
import itertools
import json
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parent
DB = ROOT.parents[4] / "crates/weird-agrv2k/data/chipdb"
for name, sha in json.loads((ROOT / "manifest.json").read_text()).items():
    assert hashlib.sha256((ROOT / name).read_bytes()).hexdigest() == sha, name

with (DB / "pips_io.csv").open() as stream:
    tile = {(row["mux"], int(row["sel"])): (8 + int(row["byte"]), int(row["mask"]))
            for row in csv.DictReader(stream) if row["x"] == "0" and row["y"] == "4"}

with (DB / "special_routes_l48_left_output.csv").open() as stream:
    lanes = [[] for _ in range(4)]
    for row in csv.DictReader(stream):
        lane = lanes[int(row["lane"])]
        assert int(row["step"]) == len(lane)
        lane.append((row["src_wire"], row["dst_wire"]))


def image(path):
    data = gzip.decompress(path.read_bytes())
    assert len(data) == 99_944
    crc = 0xffffffff
    for byte in data[:-4]:
        crc ^= byte << 24
        for _ in range(8):
            crc = ((crc << 1) ^ (0x04c11db7 if crc >> 31 else 0)) & 0xffffffff
    assert crc ^ 0xffffffff == int.from_bytes(data[-4:], "big")
    return data


def enabled(data, mux, sel):
    offset, mask = tile[mux, sel]
    return bool(data[offset] & mask)


def verify_enables(data, pins):
    for slot in range(4):
        for bank in range(4):
            assert enabled(data, f"CFG_IOMUX{bank}", 7 * slot + 6) == (25 + slot not in pins)


def check_combinational_design(name, cells):
    source, = cells["mcu_haddr2"]["connections"]["DIN"]
    luts = {c["connections"]["F"][0]: c for c in cells.values() if c["type"] == "GENERIC_SLICE"}
    for address_bit in (0, 1):
        def values(bit):
            if bit == source:
                return {address_bit}
            if isinstance(bit, str) and bit in ("0", "1"):
                return {int(bit)}
            if bit not in luts:
                return {0, 1}
            lut = luts[bit]
            assert int(lut["parameters"]["FF_USED"], 2) == 0
            init = int(lut["parameters"]["INIT"], 2)
            combinations = itertools.product(*(values(b) for b in lut["connections"]["I"]))
            return {(init >> sum(v << i for i, v in enumerate(inputs))) & 1 for inputs in combinations}

        for cell in cells.values():
            if cell["type"] == "GENERIC_IOB":
                slot = int(cell["attributes"]["NEXTPNR_BEL"].removeprefix("X0Y4_IOB"))
                inverse = name.startswith("invert") or (name == "complement" and slot == 3)
                assert values(cell["connections"]["I"][0]) == {address_bit ^ inverse}, (name, slot)


subsets = set()
for d in sorted((ROOT / "source").iterdir()):
    data = image(d / "fabric.bin.gz")
    pins = {int(s.split()[-1].removeprefix("PIN_")) for s in (d / "board.pcf").read_text().splitlines()}
    verify_enables(data, pins)
    top = json.loads(gzip.decompress((d / "top_routed.json.gz").read_bytes()))["modules"]["top"]
    if d.name.startswith(("wire-", "invert-")) or d.name == "complement":
        check_combinational_design(d.name, top["cells"])
    active = {}
    for cell in top["cells"].values():
        attrs = cell["attributes"]
        if "AGRV2K_SPECIAL_ROUTE_LANE" not in attrs:
            continue
        slot = int(attrs["AGRV2K_SPECIAL_ROUTE_LANE"], 2)
        assert 25 + slot not in active
        assert attrs["NEXTPNR_BEL"] == f"X14Y11_SLICE{4 + slot}"
        port = "Q" if cell["connections"].get("Q") else "F"
        signal = cell["connections"][port]
        expected = lanes[slot][int(port == "F" and slot < 2):]
        routes = {n["attributes"]["ROUTING"] for n in top["netnames"].values()
                  if n["bits"] == signal and "ROUTING" in n["attributes"]}
        assert len(routes) == 1
        route = routes.pop().split(";")
        actual = {tuple(edge.split(".")) for edge in route[1::3] if edge}
        roots = {wire for wire, edge in zip(route[::3], route[1::3]) if not edge}
        assert roots == {expected[0][0]} and actual == set(expected), d
        active[25 + slot] = slot
        for sel in ((1, 5), (8, 11), (17, 18), (21, 25))[slot]:
            assert enabled(data, "CFG_IOMUX0", sel), d
    assert active.keys() == pins.intersection(range(25, 29)), d
    if d.name.startswith("mask-"):
        mask = int(d.name[5:])
        assert set(active.values()) == {i for i in range(4) if mask & (1 << i)}
        subsets.add(mask)
assert subsets == set(range(1, 16))

for d in sorted((ROOT / "supra").iterdir()):
    pins = {int(p) for p in re.findall(r"PIN_(\d+) -to", (d / "pads.asf").read_text())}
    assert "Total 0 fatals, 0 errors," in (d / "batch.log").read_text(), d
    netlist = gzip.decompress((d / "top_routed.v.gz").read_bytes()).decode()
    seen = set()
    for name, block in re.findall(r"^alta_rio (\w+)\((.*?)\);", netlist, re.M | re.S):
        pad = re.search(r"\.padio\(PIN_(\d+)\)", block)
        if not pad:
            continue
        pin = int(pad[1])
        assert ".oe(vcc)" in block
        for axis, coord in zip("xyz", (0, 4, pin - 25)):
            assert f"defparam {name}.coord_{axis} = {coord};" in netlist
        seen.add(pin)
    assert seen == pins
    verify_enables(image(d / "image.bin.gz"), pins)
print("All retained source routes, pad controls, CRCs and six vendor location checks passed.")

fixtures = ROOT.parents[4] / "crates/weird-agrv2k/tests/fixtures/fabric"
cases = ("l48-left-quad", "l48-left-complement", "l64-padfree", "l100-padfree")
# These archives predate the six X14 idle-bit corrections.
internal = ROOT.parent / "ag32-pad-free-packages-2026-12-13/source"
recorded = {
    "l64-padfree": internal / "L64-counter/fabric.bin.gz",
    "l100-padfree": internal / "L100-split/fabric.bin.gz",
}
expected_images = {case: hashlib.sha256(gzip.decompress(recorded[case].read_bytes())).hexdigest()
            if case in recorded else (fixtures / case / "fabric.sha256").read_text().strip()
            for case in cases}
packages = json.loads((ROOT / "packages.json").read_text())
assert set(packages) == {f"{arch}-{os}" for arch in ("aarch64", "x86_64")
                         for os in ("apple-darwin", "unknown-linux-gnu")}
for target, package in packages.items():
    assert package["archive"].endswith(f"-{target}.tar.xz")
    assert re.fullmatch(r"[0-9a-f]{64}", package["sha256"])
    assert package["image_sha256"] == expected_images, target
print("Four packaged compilers reproduced the four expected fixture hashes.")

original = ROOT.parent / "ag32-read-policy-release-2026-12-10/managed/wbig12"
control = ROOT / "q32-wbig12"
for filename in ("top.v", "board.pcf"):
    assert (control / filename).read_bytes() == (original / filename).read_bytes()
assert image(control / "fabric.bin.gz") == (original / "fabric.bin").read_bytes()
expected_rows = [row.split() for row in (original / "rounds.txt").read_text().splitlines()]
assert len(expected_rows) == 10
for filename in ("board.uart.log", "restore.uart.log"):
    rows = [row.split() for row in (control / filename).read_text().splitlines()]
    assert rows == expected_rows, filename
    for index, (tag, number, steps, actual, expected, errors) in enumerate(rows, 1):
        assert tag == "round" and (int(number, 16), int(steps, 16), int(errors, 16)) == (index, 1000, 0)
        assert actual == expected
print("The Q32 build reproduced its qualified image and both ten-round UART captures matched.")
