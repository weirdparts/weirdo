"""Check the archived physical routes, vendor controls and emitted pad banks."""
import csv
import gzip
import hashlib
import json
import re
import subprocess
import sys
import tempfile
import zipfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent
DB = ROOT.parents[4] / "crates/weird-agrv2k/data/chipdb"
SUPRA = ROOT.parent / "ag32-package-pads-2026-12-13"
TOP = ROOT.parent / "ag32-top-bank-2026-12-14"
FIXTURES = DB.parents[1] / "tests/fixtures/fabric"


def rows(path):
    with path.open() as stream:
        return list(csv.DictReader(stream))


def decode(raw):
    # Supra packs codes MSB first and resets its dictionary at CLEAR.
    data = int.from_bytes(raw[8:], "big")
    remaining = (len(raw) - 8) * 8
    output = bytearray(raw[:8])
    table = [bytes([n]) for n in range(256)] + [None, None]
    width, previous = 9, b""
    while remaining >= width:
        remaining -= width
        code = (data >> remaining) & ((1 << width) - 1)
        if code == 256:
            del table[258:]
            width, previous = 9, b""
            continue
        if code == 257:
            break
        word = previous + previous[:1] if code == len(table) else table[code]
        assert word
        if previous:
            table.append(previous + word[:1])
            if len(table) == 1 << width:
                width += 1
        output.extend(word)
        previous = word
    return output


crc_table = []
for n in range(256):
    c = n << 24
    for _ in range(8):
        c = ((c << 1) ^ (0x04c11db7 if c >> 31 else 0)) & 0xffffffff
    crc_table.append(c)


def checked(raw):
    assert len(raw) == 99944 and raw[:8] == bytes.fromhex("402000010000ffff")
    crc = 0xffffffff
    for byte in raw[:-4]:
        crc = ((crc << 8) ^ crc_table[(crc >> 24) ^ byte]) & 0xffffffff
    assert crc ^ 0xffffffff == int.from_bytes(raw[-4:], "big")
    return raw


def image(path):
    return checked(gzip.decompress(path.read_bytes()))


fields = {}
for name in ["pips_io", "pips_full"]:
    for r in rows(DB / (name + ".csv")):
        x, y, mux, sel = int(r["x"]), int(r["y"]), r["mux"], int(r["sel"])
        if name == "pips_io" or mux.startswith("CFG_RMUX"):
            fields[x, y, mux, sel] = (int(r["byte"]) + 8, int(r["mask"]))


def cells(x, y):
    # X1 and X6 sit outside the named columns of the cell table.
    cx, offset = (x, 0) if y else {1: (1, 27), 6: (2, 9), 7: (1, 0), 8: (2, 0)}.get(x, (x - 1, 0))
    return {(mux, sel): (i + offset, m) for (col, row, mux, sel), (i, m) in fields.items()
            if (col, row) == (cx, y) and mux.startswith(("CFG_IOMUX", "CFG_RMUX"))}


def active(raw, cell):
    i, mask = cell
    return bool(raw[i] & mask)


def bonds(pkg):
    return {r["pin"]: tuple(int(r[k]) for k in "xyz") for r in rows(DB / f"bondmap_{pkg}.csv")}


def wires(x, y, z, sx, sy, n, f):
    return f"X{sx}Y{sy}_RMUX{n:02}", f"X{x}Y{y}_RMUX{f:02}", f"X{x}Y{y}_IOMUX{z:02}"


def vendor_control(name):
    folder = SUPRA / name
    sites = bonds(name.split("-")[0])
    pins = {line.split()[3]: line.split()[1] for line in (folder / "pads.asf").read_text().splitlines()}
    routed = gzip.decompress((folder / "top_routed.v.gz").read_bytes()).decode()
    outputs = set()
    for cell, block in re.findall(r"^alta_rio (\w+)\((.*?)\);", routed, re.M | re.S):
        pad = re.search(r"\.padio\((pad\d+)\)", block)
        if pad and ".oe(vcc)" in block:
            site = sites[pins[pad[1]]]
            for axis, coord in zip("xyz", site):
                assert f"defparam {cell}.coord_{axis} = {coord};" in routed
            outputs.add(site)
    return checked(decode((folder / "top.bin").read_bytes())), outputs


for path, sha in json.loads((ROOT / "manifest.json").read_text()).items():
    assert hashlib.sha256((ROOT / path).read_bytes()).hexdigest() == sha, path
baseline = ROOT.parent / "ag32-read-policy-release-2026-12-10/managed/wbig12/fabric.bin"
assert hashlib.sha256(baseline.read_bytes()).hexdigest() == (ROOT / "wbig12.sha256").read_text().strip()
controls = {d.name: vendor_control(d.name) for d in SUPRA.glob("*-*") if (d / "top.bin").exists()}
assert len(controls) == 12
lanes = {}
tile = {}
composed = set()
for r in rows(ROOT / "routes.csv"):
    x, y, z, sx, sy, n, f, a, b = map(int, list(r.values())[:-1])
    site = x, y, z
    if (x, y) not in tile:
        tile[x, y] = cells(x, y)
    bank = tile[x, y]
    width = 6 if y else 4
    assert f % width == 0
    feed = [bank[f"CFG_RMUX{f//8}", sel] for sel in (a, b)]
    select = [bank["CFG_IOMUX0", z*7 + k] for k in (f//width % 4, 4 + f//width//4)]
    park = [bank[f"CFG_IOMUX{g//6}", g%6*7 + 6] for g in range(z, 4*width, width)]
    witnesses = [raw for raw, outputs in controls.values() if site in outputs]
    assert witnesses and all(not any(active(raw, c) for c in park) for raw in witnesses), site
    route = wires(x, y, z, sx, sy, n, f)
    assert site not in lanes
    lanes[site] = route, feed + select, park
    if (x, y) == (0, 4) and z < 4:
        assert r["control"] == "L48-mask-15"
        ref = image(ROOT.parent / "ag32-l48-left-outputs-2026-12-14/source/mask-15/fabric.bin.gz")
    elif r["control"] == "composed":
        composed.add(site)
        continue
    else:
        ref, outputs = controls[r["control"]]
        assert site in outputs
        # The source logic mux must also be active in this particular build.
        group = n % 6 * 10
        assert sum(active(ref, fields[sx, sy, f"CFG_RMUX{n//6}", k])
                   for k in range(group, group + 10)) == 2, site
    assert all(active(ref, c) for c in feed + select), site
    assert not any(active(ref, c) for c in park), site

assert len(lanes) == 55 and composed == {(0, 3, 0), (0, 3, 3), (8, 0, 2), (20, 0, 0)}
assert len({route[1] for route, _, _ in lanes.values()}) == len(lanes)
# Four paths combine independently observed edges to avoid shared or refused feeders.
edges = set()
with (DB / "pip_usage.csv").open() as stream:
    for r in csv.DictReader(stream):
        if r["dst_y"] == "0" or r["dst_x"] == "0":
            edges.add((f"X{r['src_x']}Y{r['src_y']}_{r['src_res']}",
                       f"X{r['dst_x']}Y{r['dst_y']}_{r['dst_res']}"))
hops = {r["pip"]: r for r in rows(DB.parent / "engine/q32_vendor_hops.csv")}
for site in composed:
    (src, local, dst), bits, _ = lanes[site]
    assert (local, dst) in edges and ((src, local) in edges or f"{src}.{local}" in hops), site
    if site == (8, 0, 2):
        # Same bottom entry and selector on adjacent X7 in the vendor capture.
        assert lanes[7, 0, 1][0][:2] == tuple(w.replace("X8", "X7") for w in (src, local))
        assert bits[:2] == [tile[8, 0]["CFG_RMUX1", s] for s in (0, 3)]
    else:
        hop = hops[f"{src}.{local}"]
        assert bits[:2] == [tile[site[:2]][hop["cfg"], int(s)] for s in hop["selections"].split()]

checked_cells = {cell for bank in tile.values() for cell in bank.values()}
checked_cells.update(cell for (x, y, mux, sel), cell in fields.items()
                     if not mux.startswith("CFG_RMUX") or y == 13)
top_cells = {cell for (x, y, mux, sel), cell in fields.items() if y == 13}
top_cells.update((8 + byte, mask) for byte, mask in [
    (429, 3), (547, 24), (545, 64), (546, 128), (1009, 64), (1010, 128),
    (2517, 1), (2633, 2), (2519, 48), (2169, 192), (2170, 128), (2633, 192), (2634, 128)])
checked_cells.update(top_cells)
projects = zipfile.ZipFile(ROOT / "projects.zip")
names = set()
for pkg, count in (("L64", 49), ("L100", 78)):
    pins = bonds(pkg)
    assert len(pins) == count
    idle = image(ROOT.parent / f"ag32-large-top-outputs-2026-12-14/supra/{pkg}-idle/image.bin.gz")
    full = image(TOP / f"source/{pkg}-full/fabric.bin.gz")
    groups = {"all": list(pins), "reverse": list(reversed(pins))}
    for edge in ("LEFT", "RIGHT", "BOTTOM"):
        groups[edge.lower()] = [r["pin"] for r in rows(DB / f"bondmap_{pkg}.csv") if r["edge"] == edge]
    groups.update({pin[4:]: [pin] for pin, (x, y, z) in pins.items()
                   if y != 13 and not (x == 0 and y == 4 and z < 4)})
    for name, wanted in groups.items():
        key = f"{pkg}-{name}/"
        names.add(key)
        assignments = [line.split()[1:] for line in projects.read(key + "board.pcf").decode().splitlines()]
        assert assignments == [[f"q{i}", pin] for i, pin in enumerate(wanted)]
        assert json.loads(projects.read(key + "request.json"))["device"] == "AGRV2K" + pkg
        assert b"0 unmapped" in projects.read(key + "build.log")
        raw = checked(projects.read(key + "fabric.bin"))
        module = json.loads(projects.read(key + "top.validated-routed.json"))["modules"]["top"]
        expected = bytearray(idle)
        if name in ("all", "reverse"):
            # The top-bank record predates the bottom park corrections.
            for i, mask in top_cells:
                expected[i] = (expected[i] & ~mask) | (full[i] & mask)
        for port, pin in assignments:
            x, y, z = pins[pin]
            pad, = [c for k, c in module["cells"].items() if k.endswith("." + port) and c["type"] == "GENERIC_IOB"]
            assert pad["attributes"]["NEXTPNR_BEL"] == f"X{x}Y{y}_OPAD{z}"
            bit, = pad["connections"]["I"]
            route, = {n["attributes"]["ROUTING"] for n in module["netnames"].values()
                      if n["bits"] == [bit] and "ROUTING" in n["attributes"]}
            edges = [pip.split(".") for pip in route.split(";")[1::3] if pip]
            if y == 13:
                assert any(dst == f"X{x}Y13_IOMUX{z:02}" for src, dst in edges)
                continue
            (src, local, dst), sets, clears = lanes[x, y, z]
            assert [a for a, b in edges if b == dst] == [local]
            assert [a for a, b in edges if b == local] == [src]
            for i, mask in sets:
                assert not expected[i] & mask
                expected[i] |= mask
            for i, mask in clears:
                assert expected[i] & mask
                expected[i] &= ~mask
        assert raw[8:121] == idle[8:121]
        for i, mask in checked_cells:
            assert not (raw[i] ^ expected[i]) & mask, (key, i - 8, mask)
        if name == "all":
            sha = FIXTURES / f"{pkg.lower()}-ring/fabric.sha256"
            assert hashlib.sha256(raw).hexdigest() == sha.read_text().strip()
assert len(names) == 89 and {p.split("/")[0] + "/" for p in projects.namelist()} == names
rejections = (ROOT / "rejections.log").read_text().splitlines()
assert len(rejections) == 16 and all("Error: the fabric did not build" in line for line in rejections)
assert {tuple(line.split()[:2]) for line in rejections} == {
    (pkg, mode) for pkg in ("L64", "L100") for mode in (
        "input", "bidirectional", "tristate", "duplicate", "outside", "gap", "unassigned", "wrong-port")}
print(f"Verified {len(names)} projects, {len(checked_cells)} pad cell masks per image and 12 vendor controls.")


def replay(key):
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        for f in ("top.v", "board.pcf"):
            (work / f).write_bytes(projects.read(key + f))
        req = json.loads(projects.read(key + "request.json"))
        req["directory"] = tmp
        path = work / "request.json"
        path.write_text(json.dumps(req))
        subprocess.run([engine, "build", path], check=True, timeout=300)
        assert (work / "fabric.bin").read_bytes() == projects.read(key + "fabric.bin"), key


if len(sys.argv) == 2:
    engine = Path(sys.argv[1]).resolve()
    with ThreadPoolExecutor(3) as pool:
        list(pool.map(replay, sorted(names)))
    print("All 89 images reproduced.")
