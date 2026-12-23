"""Verify the retained source, vendor and Saleae records with Python's standard library."""
import csv
import gzip
import hashlib
import json
import lzma
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parent
DB = ROOT.parents[4] / "crates/weird-agrv2k/data/chipdb"


# This capture predates the X1Y0 and X6Y0 idle-pad correction.
prior_images = json.loads((ROOT.parent / "ag32-output-ring-2026-12-14/prior-images.json").read_text())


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


with (DB / "pips_full.csv").open() as stream:
    feeds = {(int(r["x"]), r["mux"], int(r["sel"])): (int(r["byte"]) + 8, int(r["mask"]))
             for r in csv.DictReader(stream) if r["y"] == "13" and r["mux"].startswith("CFG_RMUX")}

# X14 is adjacent to the RAM column. These masks are relative to the payload.
boundary = {
    (0, 12, 32, 8): ([(429, 3), (547, 24)], [(545, 64), (546, 128), (1009, 64), (1010, 128)]),
    (2, 12, 9, 12): ([(2517, 1), (2633, 2), (2519, 48)], [(2169, 64), (2170, 128), (2633, 64), (2634, 128)]),
}
checked = list(fields.values()) + list(feeds.values())
checked.extend((8 + i, mask) for groups in boundary.values() for group in groups for i, mask in group)
checked.extend([(8 + 2169, 128), (8 + 2633, 128)])
observations = json.loads((ROOT / "supra/routes.json").read_text())
selectors = {}
for paths in observations.values():
    for x, z, y, source, feeder, codes in paths:
        key = (x, z, y, source, feeder)
        assert selectors.setdefault(key, codes) == codes


def output_route(top, port, x, z):
    cell, = [c for k, c in top["cells"].items() if k.endswith("." + port) and c["type"] == "GENERIC_IOB"]
    assert cell["attributes"]["NEXTPNR_BEL"] == f"X{x}Y13_OPAD{z}"
    value, = cell["connections"]["I"]
    route, = {n["attributes"]["ROUTING"] for n in top["netnames"].values()
              if n["bits"] == [value] and "ROUTING" in n["attributes"]}
    edges = [p.split(".") for p in route.split(";")[1::3] if "." in p]
    local, = [src for src, dst in edges if dst == f"X{x}Y13_IOMUX{z:02}"]
    feeder = int(re.fullmatch(f"X{x}Y13_RMUX([0-9]+)", local)[1])
    upstream, = [src for src, dst in edges if dst == local]
    y, source = map(int, re.fullmatch(f"X{x}Y([0-9]+)_RMUX([0-9]+)", upstream).groups())
    return y, source, feeder


def activate(expected, x, z, y, source, feeder):
    codes = selectors[x, z, y, source, feeder]
    if x == 14:
        active, parked = boundary[z, y, source, feeder]
        for i, mask in active:
            expected[8 + i] |= mask
        for i, mask in parked:
            expected[8 + i] &= ~mask
        return
    for index in range(z, 16, 4):
        i, mask = fields[x - 1, 13, f"CFG_IOMUX{index // 6}", 7 * (index % 6) + 6]
        assert expected[i] & mask
        expected[i] &= ~mask
    for sel in (feeder // 4 % 4, 4 + feeder // 16):
        i, mask = fields[x - 1, 13, "CFG_IOMUX0", 7 * z + sel]
        expected[i] |= mask
    assert len(codes) == 2
    for sel in codes:
        i, mask = feeds[x - 1, f"CFG_RMUX{feeder // 8}", sel]
        expected[i] |= mask


for pkg, size in (("L64", 16), ("L100", 24)):
    with (DB / f"bondmap_{pkg}.csv").open() as stream:
        pins = {r["pin"]: (int(r["x"]), int(r["z"])) for r in csv.DictReader(stream) if r["edge"] == "TOP"}
    assert len(pins) == size
    prior = ROOT.parent / "ag32-large-top-outputs-2026-12-14"
    idle = image(prior / f"supra/{pkg}-idle/image.bin.gz")
    cases = {d.name.split("-", 1)[1]: d for d in (ROOT / "source").glob(pkg + "-*")}
    assert set(cases) == {p[4:] for p in pins} | {
        "full", "reverse", "pair", "x14", "quad", "quad-swap", "triple", "triple-swap"}
    for name, d in cases.items():
        assert json.loads((d / "request.json").read_text())["device"] == "AGRV2K" + pkg
        assert "0 unmapped" in (d / "build.log").read_text()
        raw = image(d / "fabric.bin.gz")
        top = json.loads(gzip.decompress((d / "top_routed.json.gz").read_bytes()))["modules"]["top"]
        pcf = {line.split()[1]: line.split()[2] for line in (d / "board.pcf").read_text().splitlines()}
        assigned = [pcf[f"q{i}"] for i in range(len(pcf))]
        assert len(set(assigned)) == len(assigned)
        if name.isdigit():
            assert assigned == ["PIN_" + name]
        if name in ("full", "reverse"):
            assert assigned == (list(pins) if name == "full" else list(reversed(pins)))
        if name.startswith("triple"):
            order = [(19, 0), (19, 1), (18, 3)]
            assert [pins[p] for p in assigned] == (order[::-1] if name.endswith("swap") else order)
        expected = bytearray(idle)
        for port, pin in pcf.items():
            x, z = pins[pin]
            activate(expected, x, z, *output_route(top, port, x, z))
        assert raw[8:121] == idle[8:121]
        for i, mask in checked:
            assert not (expected[i] ^ raw[i]) & mask, (d.name, i - 8, mask)
        if name == "full":
            assert hashlib.sha256(raw).hexdigest() == prior_images[f"{pkg.lower()}-top-bank"]

captures = sorted((ROOT / "diretta").glob("L*"))
assert len(captures) == 4
for d in captures:
    assert "99944 bytes written at address 0x20002000" in (d / "load.log").read_text()
    saved = json.loads((d / "readback.json").read_text())
    with lzma.open(d / "digital.csv.xz", "rt") as stream:
        rows = csv.reader(stream)
        header = next(rows)
        assert header[4] == "Channel 3" and header[5] == "Channel 4" and header[7] == "Channel 6"
        previous = next(rows)
        counts = {4: 0, 5: 0, 7: 0}
        first, last = {}, {}
        last_edge, last_rise = {}, {}
        half_period = {4: 40, 5: 10, 7: 20} if d.name.endswith("swap") else {4: 10, 5: 40, 7: 20}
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
            wanted = 50e6 / half_period[col]
            assert count == saved[header[col]]["rises"] and count > 150_000
            assert abs(hz - saved[header[col]]["hz"]) < .01 and abs(hz / wanted - 1) < 0.0001

original = ROOT.parent / "ag32-read-policy-release-2026-12-10/managed/wbig12/rounds.txt"
assert (ROOT / "diretta/restore.uart.log").read_text().split() == original.read_text().split()
archive = json.loads((ROOT / "packages.json").read_text())["aarch64-apple-darwin"]
for profile, sha in archive["image_sha256"].items():
    fixture = DB.parents[1] / f"tests/fixtures/fabric/{profile}/fabric.sha256"
    assert sha == prior_images.get(profile, fixture.read_text().strip()), profile
for name, sha in json.loads((ROOT / "manifest.json").read_text()).items():
    assert hashlib.sha256((ROOT / name).read_bytes()).hexdigest() == sha, name
print("Verified 56 images, 40 package outputs, four logic captures and the wbig12 UART restore.")
