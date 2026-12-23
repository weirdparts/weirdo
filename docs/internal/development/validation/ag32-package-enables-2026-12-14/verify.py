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
from collections import defaultdict
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent
DB = ROOT.parents[4] / "crates/weird-agrv2k/data/chipdb"
INPUTS = ROOT.parent / "ag32-input-ring-2026-12-14"


for path, sha in json.loads((ROOT / "manifest.json").read_text()).items():
    assert hashlib.sha256((ROOT / path).read_bytes()).hexdigest() == sha, path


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
        if name == "pips_io" or mux.startswith(("CFG_RMUX", "CFG_IMUX")):
            fields[x, y, mux, sel] = (int(r["byte"]) + 8, int(r["mask"]))


def bonds(pkg):
    return {r["pin"]: tuple(int(r[k]) for k in "xyz") for r in rows(DB / f"bondmap_{pkg}.csv")}


idle = image(ROOT.parent / "ag32-large-top-outputs-2026-12-14/supra/L100-idle/image.bin.gz")


def enables(raw):
    return {(i-8, j) for i in range(8, 121) for j in range(8) if (raw[i] ^ idle[i]) & (1 << j)}


lanes = {(x, y, z): ((byte, bit), mux, dx, dy, n, a, b)
         for x, y, z, byte, bit, mux, dx, dy, n, a, b, *_ in json.loads((INPUTS / "traces.json").read_text())}
routes = {}
for row in rows(ROOT / "routes.csv"):
    x, y, z, sx, sy, n, f, a, b = (int(row[k]) for k in "x y z sx sy source feeder a b".split())
    routes[x, y, z] = sx, sy, n, f, a, b, row["control"]
assert set(routes) == set(lanes) == set(bonds("L64").values()) | set(bonds("L100").values())
assert len({r[:3] for r in routes.values()}) == len(routes) == 79


def pad_field(raw, x, y, name, group):
    cx, offset = x, 0
    if y == 13:
        cx = x if x == 14 else x - 1
    if y == 0:
        cx, offset = {1: (1, 27), 6: (2, 9), 7: (1, 0), 8: (2, 0)}.get(x, (x - 1, 0))
    width, count = (7, 6) if name == "IOMUX" else (6 if y in (0, 13) else 7, 8)
    result = []
    for bit in range(width):
        sel = width * (group % count) + bit
        byte, mask = fields[cx, y, f"CFG_{name}{group//count}", sel]
        if (x, y) == (14, 13):
            pos = 8 * byte + 8 - mask.bit_length() + 36
            byte, mask = pos // 8, 128 >> (pos % 8)
        if raw[byte + offset] & mask:
            result.append(bit if name == "IOMUX" else sel)
    return result


def paths(raw, site):
    x, y, z = site
    slots = 4 if y in (0, 13) else 6
    for index in range(2):
        lo, hi = pad_field(raw, x, y, "IOMUX", z + index * slots)
        assert lo < 4 and 4 <= hi < 6
        f = slots * (lo + 4 * (hi - 4)) + int(index == 1 and slots == 6 and z >= 2)
        a, b = pad_field(raw, x, y, "RMUX", f)
        yield f, a, b


def logic_bits(raw, x, y, n):
    return [k for k in range(10)
            for byte, mask in [fields[x, y, f"CFG_RMUX{n//6}", 10*(n % 6) + k]] if raw[byte] & mask]


def edge(x, y):
    return ("y", y) if y in (0, 13) else ("x", x)


def inward(x, y, d):
    if y in (0, 13):
        return x, d if y == 0 else 13 - d
    return (d if x == 0 else 22 - d), y


def vendor(archive, name):
    pkg, mode, slot, seed = name.split("-")
    pins = bonds(pkg)
    raw = checked(decode(archive.read(name + "/top.bin")))
    assert b"Total 0 fatals, 0 errors" in archive.read(name + "/batch.log")
    rtl = archive.read(name + "/top.v").decode()
    ports = {line.split()[3]: pins[line.split()[1]]
             for line in archive.read(name + "/pads.asf").decode().splitlines()}
    inputs = {ports[p] for p in re.findall(r"(?:input|inout) wire (pad\d+)", rtl)}
    assert enables(raw) == {lanes[s][0] for s in inputs}, name
    text = archive.read(name + "/top_routed.v").decode()
    coords = {cell: tuple(map(int, xyz)) for cell, *xyz in re.findall(
        r"defparam (\w+)\.coord_x = (\d+);\s*defparam \1\.coord_y = (\d+);\s*defparam \1\.coord_z = (\d+);", text)}
    flags = dict(re.findall(r"defparam (\w+)\.CFG_INPUT_EN = 1'b([01]);", text))
    active = set()
    found = set()
    for cell, block in re.findall(r"^alta_rio (\w+)\((.*?)\);", text, re.M | re.S):
        pins_used = dict(re.findall(r"\.(\w+)\(([^)]*)\)", block))
        port = pins_used["padio"]
        site = ports[port]
        assert coords[cell] == site and port not in found, (name, port)
        found.add(port)
        assert int(flags[cell]) == (site in inputs)
        if pins_used["oe"] in ("gnd", "vcc"):
            continue
        assert pins_used["oe"] and pins_used["datain"] not in ("", "gnd", "vcc", pins_used["oe"])
        assert bool(pins_used["combout"]) == (mode == "io")
        active.add(site)
    assert found == set(ports)
    if mode == "mask":
        assert not active
        expected = {pins[pin] for i, pin in enumerate(pins, 1) if i & (1 << int(slot))}
        assert inputs == expected
        return raw, inputs
    assert active == {s for s in pins.values() if s[2] == int(slot)}, name
    return raw, active


# Each package pin has a distinct, nonzero binary signature across the
# input patterns. Recover the correspondence without a perimeter ordering.
with zipfile.ZipFile(ROOT / "patterns.zip") as patterns:
    for pkg, width in [("L64", 6), ("L100", 7)]:
        signatures = defaultdict(int)
        for i in range(width):
            raw, _ = vendor(patterns, f"{pkg}-mask-{i}-666")
            for loc in enables(raw):
                signatures[loc] |= 1 << i
        pins = bonds(pkg)
        assert sorted(signatures.values()) == list(range(1, len(pins) + 1))
        decoded = {i: loc for loc, i in signatures.items()}
        assert all(decoded[i] == lanes[site][0] for i, site in enumerate(pins.values(), 1))
print("Verified unique receiver signatures for all 127 mapped pins.")


# Infer the upstream source for each code from all vendor images where
# that local RMUX was selected on this edge, by either data or enable.
evidence = defaultdict(list)
witnessed = set()
with zipfile.ZipFile(ROOT / "controls.zip") as controls:
    names = sorted({key.split("/")[0] for key in controls.namelist()})
    assert len(names) == 148
    for name in names:
        raw, active = vendor(controls, name)
        for site in active:
            x, y, z = site
            data, oe = paths(raw, site)
            candidates = {(d, n) for d in range(1, 5) for n in range(96)
                          if logic_bits(raw, *inward(x, y, d), n)}
            for code in (data, oe):
                evidence[edge(x, y), code].append(candidates)
            if routes[site][-1] == name:
                assert oe == routes[site][3:6], (name, site)
                witnessed.add(site)
assert witnessed == set(routes)
for (x, y, z), (sx, sy, n, f, a, b, name) in routes.items():
    samples = evidence[edge(x, y), (f, a, b)]
    assert len(samples) >= 2
    d = abs(x - sx) + abs(y - sy)
    assert inward(x, y, d) == (sx, sy)
    assert set.intersection(*samples) == {(d, n)}, (x, y, z, name)
print("Verified 148 vendor controls and 79 enable routes.")


def affine_outputs(module, values, stages):
    # Give every external input a distinct variable. The low bit is
    # the constant term. Check all 16 rows of each placed LUT.
    clock = module["cells"]["clock"]["connections"]["CLK"] if stages else []
    pending = {}
    for cell in module["cells"].values():
        if cell["type"] != "GENERIC_SLICE":
            continue
        registered = int(cell["parameters"]["FF_USED"], 2)
        if registered:
            assert registered == 1 and cell["connections"]["CLK"] == clock
            stages -= 1
        table = int(cell["parameters"]["INIT"], 2)
        bias = table & 1
        mask = sum(1 << i for i in range(4) if ((table >> (1 << i)) & 1) != bias)
        for row in range(16):
            assert ((table >> row) & 1) == (bias ^ ((row & mask).bit_count() & 1))
        out, = cell["connections"]["Q" if registered else "F"]
        assert not cell["connections"]["F" if registered else "Q"] and out not in values and out not in pending
        pending[out] = registered, bias, [wire for i, wire in enumerate(cell["connections"]["I"]) if mask & (1 << i)]
    assert stages == 0
    while pending:
        ready = [out for out, (_, _, wires) in pending.items() if all(w in values for w in wires)]
        assert ready, "cycle or undriven slice input"
        for out in ready:
            registered, value, wires = pending.pop(out)
            for wire in wires:
                value ^= values[wire]
            # Reserve one block of 128 variables per sampling edge so
            # serial bits from different cycles cannot cancel.
            values[out] = value << (128 * registered)
    return values


def state(raw, site):
    x, y, z = site
    width = 4 if y in (0, 13) else 6
    return [pad_field(raw, x, y, "IOMUX", z + i * width) for i in range(4)]


parked = {s: state(idle, s) for s in lanes}
fixed = {}
with zipfile.ZipFile(ROOT.parent / "ag32-output-ring-2026-12-14/projects.zip") as outputs:
    for pkg in ["L64", "L100"]:
        raw = checked(outputs.read(pkg + "-all/fabric.bin"))
        for site in bonds(pkg).values():
            data = next(paths(raw, site))
            assert fixed.setdefault(site, data) == data
for tile in {s[:2] for s in routes}:
    sites = [s for s in routes if s[:2] == tile]
    assert len({fixed[s][0] for s in sites} | {routes[s][3] for s in sites}) == 2 * len(sites)


def project(key, pins, mode, name):
    raw = checked(projects.read(key + "fabric.bin"))
    assert b"0 unmapped" in projects.read(key + "build.log")
    request = json.loads(projects.read(key + "request.json"))
    assert request["device"] == "AGRV2K" + key.split("-")[0]
    seed = {"L100-io-shift/": 4, "L64-mix-2/": 2}.get(key, 1)
    assert request["seed_waves"] == [[seed]]
    module = json.loads(projects.read(key + "top.validated-routed.json"))["modules"]["top"]
    pairs = [line.split()[1:] for line in projects.read(key + "board.pcf").decode().splitlines()]
    group = list(pins) if mode == "mix" or name in ("all", "shift") else [next(iter(pins)) if name == "drain" else "PIN_" + name]
    assert [p for port, p in pairs if port.startswith("q")] == group
    assert len({pin for _, pin in pairs}) == len(pairs) == len(module["ports"])
    assigned = {pins[pin] for _, pin in pairs}
    for s in lanes.keys() - assigned:
        assert state(raw, s) == parked[s], (key, s)
    cells = module["cells"]
    nets = {net["bits"][0]: set(net["attributes"]["ROUTING"].split(";")[1::3])
            for net in module["netnames"].values() if len(net["bits"]) == 1 and "ROUTING" in net["attributes"]}
    values, expected, inputs = {}, [], set()
    if name == "shift":
        assert request["sysclk_mhz"] == 10 and b"PASS at 10.00 MHz" in projects.read(key + "build.log")
        bit, = cells["mcu_haddr2"]["connections"]["DIN"]
        values[bit] = 4
    elif name == "all" or mode == "mix":
        for i in [2, 3]:
            bit, = cells[f"mcu_haddr{i}"]["connections"]["DIN"]
            values[bit] = 1 << i
    for port, pin in pairs:
        site = x, y, z = pins[pin]
        pad, = [c for k, c in cells.items() if c["type"] == "GENERIC_IOB"
                and k.endswith(("." + port, "." + port + "[0]"))]
        con = pad["connections"]
        if mode == "mix":
            kind = ("IPAD", "OPAD", "OEPAD", "IOB")[(group.index(pin) + int(name)) % 4]
        elif pin in group:
            kind = "IOB" if mode == "io" else "OEPAD"
        else:
            kind = "OPAD" if port == "r" else "IPAD"
        assert pad["attributes"]["NEXTPNR_BEL"] == f"X{x}Y{y}_{kind}{z}"
        if kind in ("IOB", "IPAD"):
            inputs.add(site)
            bit, = con["O"]
            assert bit not in values
            values[bit] = {"d": 4, "e": 8}.get(port, 1 << (int(pin[4:]) + 4))
            _, mux, dx, dy, n, a, b = lanes[site]
            assert f"X{x}Y{y}_InputMUX{mux:02}.X{dx}Y{dy}_RMUX{n:02}" in nets[bit]
            assert logic_bits(raw, dx, dy, n) == [a, b]
        if kind in ("IOB", "OEPAD"):
            data, oe = paths(raw, site)
            sx, sy, n, f, a, b, _ = routes[site]
            assert data == fixed[site] and oe == (f, a, b), (key, site, data, oe)
            assert state(raw, site)[2:] == [[], []]
            assert len(logic_bits(raw, sx, sy, n)) == 2
            terminal = z + (4 if y in (0, 13) else 6)
            local = f"X{x}Y{y}_RMUX{f:02}"
            en, = con["EN"]
            assert f"X{sx}Y{sy}_RMUX{n:02}.{local}" in nets[en]
            assert f"{local}.X{x}Y{y}_IOMUX{terminal:02}" in nets[en]
            if name == "shift":
                age = 2 * group.index(pin) + 1
                expected.extend([(con["I"][0], 4 << (128 * age)), (en, 4 << (128 * (age + 1)))])
            elif mode == "mix":
                expected.extend([(con["I"][0], 1 if kind == "IOB" else 4), (en, 8 if kind == "IOB" else 9)])
            else:
                expected.extend([(con["I"][0], 0 if name == "drain" else 4), (en, 8)])
        elif kind == "OPAD":
            assert next(paths(raw, site)) == fixed[site] and state(raw, site)[1:] == [[], [], []]
            expected.append((con["I"][0], 4 if mode == "mix" else 1 ^ (1 << (int(group[0][4:]) + 4))))
        else:
            assert state(raw, site) == [[6], [6], [], []]
    assert enables(raw) == {lanes[s][0] for s in inputs}, key
    if mode == "mix" or (mode == "io" and name in ("all", "shift")):
        parity = sum(1 << (int(p[4:]) + 4) for p in pins if pins[p] in inputs)
        expected.append((cells["mcu_h0"]["connections"]["DOUT"][0], parity))
    values = affine_outputs(module, values, 2 * len(pins) if name == "shift" else 0)
    assert all(values[wire] == expr for wire, expr in expected), key
    return len(lanes) - len(assigned)


projects = zipfile.ZipFile(ROOT / "projects.zip")
names = set()
idle_count = 0
for pkg in ("L64", "L100"):
    pins = bonds(pkg)
    for rotation in range(4):
        key = f"{pkg}-mix-{rotation}/"
        names.add(key)
        idle_count += project(key, pins, "mix", str(rotation))
    for mode in ("tri", "io"):
        for name in [pin[4:] for pin in pins] + ["drain", "all", "shift"]:
            key = f"{pkg}-{mode}-{name}/"
            names.add(key)
            idle_count += project(key, pins, mode, name)
assert len(names) == 274 and {p.split("/")[0] + "/" for p in projects.namelist()} == names
for key, fixture in [("L64-io-56", "l64-bidir"), ("L100-tri-drain", "l100-tristate")]:
    sha = DB.parents[1] / "tests/fixtures/fabric" / fixture / "fabric.sha256"
    assert hashlib.sha256(projects.read(key + "/fabric.bin")).hexdigest() == sha.read_text().strip()
errors = (ROOT / "rejections.log").read_text().splitlines()
assert len(errors) == 16 and all("Error: the fabric did not build" in line for line in errors)
assert {tuple(line.split()[:2]) for line in errors} == {
    (pkg, mode) for pkg in ("L64", "L100") for mode in (
        "input-clock", "unbound-readback", "unmapped-tristate", "duplicate", "outside", "gap", "unassigned", "wrong-port")}
print(f"Verified {len(names)} images, placed logic, {idle_count} parked pads and 16 rejections.")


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
    print("All 274 images reproduced.")
