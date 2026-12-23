"""Verify the retained source, vendor and Saleae records with Python's standard library."""
import csv
import gzip
import hashlib
import itertools
import json
import lzma
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parent
DB = ROOT.parents[4] / "crates/weird-agrv2k/data/chipdb"
PACKAGES = {"L64": [22, 21], "L100": [31, 30]}


def image(path):
    raw = gzip.decompress(path.read_bytes())
    assert len(raw) == 99_944 and raw[:8] == bytes.fromhex("402000010000ffff"), path
    crc = 0xffffffff
    for b in raw[:-4]:
        crc = ((crc << 8) ^ crc_table[(crc >> 24) ^ b]) & 0xffffffff
    assert crc ^ 0xffffffff == int.from_bytes(raw[-4:], "big"), path
    return raw


crc_table = []
for n in range(256):
    c = n << 24
    for _ in range(8):
        c = ((c << 1) ^ (0x04c11db7 if c >> 31 else 0)) & 0xffffffff
    crc_table.append(c)

with (DB / "pips_io.csv").open() as stream:
    fields = {(int(r["x"]), int(r["y"]), r["mux"], int(r["sel"])):
              (int(r["byte"]) + 8, int(r["mask"])) for r in csv.DictReader(stream)}
assert len(fields) == len(set(fields.values())) == 9506


def vendor(pkg, case, pins):
    path = ROOT / "supra" / f"{pkg}-{case}"
    assert "Total 0 fatals, 0 errors," in (path / "batch.log").read_text()
    assert set(map(int, re.findall(r"PIN_(\d+) -to", (path / "pads.asf").read_text()))) == set(pins)
    netlist = gzip.decompress((path / "top_routed.v.gz").read_bytes()).decode()
    placed = set()
    for name, connections in re.findall(r"^alta_rio (\w+)\((.*?)\);", netlist, re.M | re.S):
        pad = re.search(r"\.padio\(PIN_(\d+)\)", connections)
        if pad:
            pin = int(pad[1])
            assert ".oe(vcc)" in connections
            for axis, coord in zip("xyz", (19, 13, PACKAGES[pkg].index(pin))):
                assert f"defparam {name}.coord_{axis} = {coord};" in netlist
            placed.add(pin)
    assert placed == set(pins)
    return image(path / "image.bin.gz")


def logic_values(cells, bit, address):
    if bit == cells["mcu_haddr2"]["connections"]["DIN"][0]:
        return {address}
    if bit in ("0", "1"):
        return {int(bit)}
    lut = next((c for c in cells.values()
                if c["type"] == "GENERIC_SLICE" and c["connections"]["F"] == [bit]), None)
    if lut is None:
        return {0, 1}
    assert not int(lut["parameters"]["FF_USED"], 2)
    init = int(lut["parameters"]["INIT"], 2)
    inputs = itertools.product(*(logic_values(cells, b, address) for b in lut["connections"]["I"]))
    return {(init >> sum(v << i for i, v in enumerate(row))) & 1 for row in inputs}


for pkg, pins in PACKAGES.items():
    idle = vendor(pkg, "idle", [])
    matched = [vendor(pkg, f"match-{p}", [p]) for p in pins]
    dual = vendor(pkg, "-".join(map(str, pins)), pins)
    combined = vendor(pkg, "match-pair", pins)
    for slot, p in enumerate(pins):
        single = vendor(pkg, p, [p])
        # A different vendor driver can select a different feeder. Every
        # park bit, including the two companion muxes, must agree.
        for bank, sel in ((0, 6), (0, 34), (1, 20), (2, 6)):
            i, mask = fields[18, 13, f"CFG_IOMUX{bank}", sel + 7 * slot]
            assert idle[i] & mask and all(not v[i] & mask for v in (single, matched[slot], dual))
    for case in sorted((ROOT / "source").glob(pkg + "-*")):
        req = json.loads((case / "request.json").read_text())
        assert req["device"] == "AGRV2K" + pkg
        pcf = {row.split()[1]: int(row.split()[2][4:]) for row in (case / "board.pcf").read_text().splitlines()}
        raw = image(case / "fabric.bin.gz")
        top = json.loads(gzip.decompress((case / "top_routed.json.gz").read_bytes()))["modules"]["top"]
        for port, pin in pcf.items():
            z = pins.index(pin)
            cell, = [c for k, c in top["cells"].items() if k.endswith("." + port) and c["type"] == "GENERIC_IOB"]
            assert cell["attributes"]["NEXTPNR_BEL"] == f"X19Y13_OPAD{z}"
            value, = cell["connections"]["I"]
            nets = [n for n in top["netnames"].values() if n["bits"] == [value]]
            routes = {n["attributes"]["ROUTING"] for n in nets if "ROUTING" in n["attributes"]}
            route, = routes
            a, b = ((55, 8), (19, 24))[z]
            edges = route.split(";")[1::3]
            assert f"X19Y9_RMUX{a:02}.X19Y13_RMUX{b:02}" in edges
            assert f"X19Y13_RMUX{b:02}.X19Y13_IOMUX{z:02}" in edges
            if case.name.endswith("-comb"):
                for address in (0, 1):
                    assert logic_values(top["cells"], value, address) == {address ^ z}
        base = idle
        if case.name.endswith("-comb"):
            base = image(ROOT.parent / f"ag32-pad-free-packages-2026-12-13/supra/{pkg}-xor/image.bin.gz")
        assert raw[8:121] == base[8:121] == idle[8:121] == combined[8:121]
        assert all(v[8:121] == raw[8:121] for v in matched)
        for i, mask in fields.values():
            expected = base[i]
            for pin in pcf.values():
                expected ^= matched[pins.index(pin)][i] ^ idle[i]
            assert not (expected ^ raw[i]) & mask, (case, i, mask)
            if len(pcf) == 2:
                assert not (combined[i] ^ base[i] ^ idle[i] ^ raw[i]) & mask
    for case, message in {"input": "scalar output", "inout": "dynamic-output pin", "missing": "PCF assignment",
                          "foreign": "outside its top-edge", "duplicate": "assigned to both",
                          "unbound": "requires a PCF", "wrongpackage": "outside its top-edge"}.items():
        assert message in (ROOT / "refusals" / f"{pkg}-{case}" / "run.log").read_text(), case

for d in sorted((ROOT / "diretta").glob("L*-*")):
    tested = image(ROOT / "source" / d.name / "fabric.bin.gz")
    control = image(d / "q32-control.bin.gz")
    changed = {i: a ^ b for i, (a, b) in enumerate(zip(tested[:-4], control[:-4])) if a != b}
    assert changed == dict(fields[22, 4, "CFG_IOMUX" + str(bank), sel] for bank, sel in ((0, 2), (0, 7), (1, 9)))
    saved = json.loads((d / "readback.json").read_text())
    with lzma.open(d / "digital.csv.xz", "rt") as stream:
        rows = csv.reader(stream)
        header = next(rows)
        assert header[4] == "Channel 3" and header[7] == "Channel 6"
        previous = next(rows)
        counts = {4: 0, 7: 0}
        first, last = {}, {}
        last_edge, last_rise = {}, {}
        half_period = {4: 10, 7: 20} if d.name.endswith("both") else {4: 20, 7: 10}
        for row in rows:
            for col in counts:
                if previous[col] == row[col]:
                    continue
                t = float(row[0])
                sample = round(t * 100_000_000)
                if col in last_edge:
                    assert abs(sample - last_edge[col] - half_period[col]) <= 1
                last_edge[col] = sample
                if row[col] == "1":
                    if col in last_rise:
                        assert abs(sample - last_rise[col] - 2 * half_period[col]) <= 1
                    last_rise[col] = sample
                    first.setdefault(col, t)
                    last[col] = t
                    counts[col] += 1
            previous = row
        for col, count in counts.items():
            hz = (count - 1) / (last[col] - first[col])
            wanted = 5e6 if (col == 4) != d.name.endswith("swap") else 2.5e6
            assert count == saved[header[col]]["rises"] and count > 200_000
            assert abs(hz - saved[header[col]]["hz"]) < .01 and abs(hz / wanted - 1) < 0.0001

original = ROOT.parent / "ag32-read-policy-release-2026-12-10/managed/wbig12/rounds.txt"
assert (ROOT / "diretta/wbig12-rebuild/fabric.sha256").read_text().strip() == hashlib.sha256((original.parent / "fabric.bin").read_bytes()).hexdigest()
assert (ROOT / "diretta/restore.uart.log").read_text().split() == original.read_text().split()

streamer = json.loads((ROOT.parent / "ag32-repairs-2026-12-08/managed-checks.json").read_text())
assert (ROOT / "diretta/wlm-rebuild/fabric.sha256").read_text().strip() == streamer["projects"]["wlm"]["image_sha256"]
assert "106.86 MHz (PASS at 100.00 MHz)" in (ROOT / "diretta/wlm-rebuild/build.log").read_text()

fixtures = ROOT.parents[4] / "crates/weird-agrv2k/tests/fixtures/fabric"
profiles = ["l48-left-quad", "l64-top-pair", "l100-top-pair", "l64-padfree", "l100-padfree"]
# These archives predate the six X14 idle-bit corrections.
internal = ROOT.parent / "ag32-pad-free-packages-2026-12-13/source"
recorded = {
    "l64-padfree": internal / "L64-counter/fabric.bin.gz",
    "l100-padfree": internal / "L100-split/fabric.bin.gz",
    "l64-top-pair": ROOT / "source/L64-both/fabric.bin.gz",
    "l100-top-pair": ROOT / "source/L100-both/fabric.bin.gz",
}
expected = {case: hashlib.sha256(gzip.decompress(recorded[case].read_bytes())).hexdigest()
            if case in recorded else (fixtures / case / "fabric.sha256").read_text().strip()
            for case in profiles}
hosts = json.loads((ROOT / "packages.json").read_text())
assert set(hosts) == {f"{arch}-{os}" for arch in ("aarch64", "x86_64")
                      for os in ("apple-darwin", "unknown-linux-gnu")}
for target, record in hosts.items():
    assert record["archive"].endswith(f"-{target}.tar.xz") and record["image_sha256"] == expected, target

manifest = json.loads((ROOT / "manifest.json").read_text())
for name, sha in manifest.items():
    assert hashlib.sha256((ROOT / name).read_bytes()).hexdigest() == sha, name
print("Verified 14 source images, all measured pad fields, 14 rejected requests, four SRAM captures, four packaged compilers and the wbig12 restoration.")
