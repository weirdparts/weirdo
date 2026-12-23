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
import zlib
from collections import Counter, defaultdict
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent
DB = ROOT.parents[4] / "crates/weird-agrv2k/data/chipdb"
SUPRA = ROOT.parent / "ag32-package-pads-2026-12-13"
FIXTURES = DB.parents[1] / "tests/fixtures/fabric"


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


def vendor_control(folder):
    sites = bonds(folder.name.split("-")[0])
    ports = {l.split()[3]: sites[l.split()[1]] for l in (folder / "pads.asf").read_text().splitlines()}
    inputs = {ports[p] for p in re.findall(r"input wire (pad\d+)", (folder / "top.v").read_text())}
    text = gzip.decompress((folder / "top_routed.v.gz").read_bytes()).decode()
    coords = {cell: tuple(map(int, xyz)) for cell, *xyz in re.findall(
        r"defparam (\w+)\.coord_x = (\d+);\s*defparam \1\.coord_y = (\d+);\s*defparam \1\.coord_z = (\d+);", text)}
    sources = {}
    for cell, block in re.findall(r"^alta_rio (\w+)\((.*?)\);", text, re.M | re.S):
        if ".oe(gnd)" in block:
            assert coords[cell] == ports[re.search(r"\.padio\((pad\d+)\)", block)[1]]
            sources[re.search(r"\.combout\(([^)]+)\)", block)[1]] = coords[cell]
    assert inputs == set(sources.values())
    sinks = defaultdict(set)
    for cell, block in re.findall(r"^alta_slice (\w+)\((.*?)\);", text, re.M | re.S):
        for axis, net in re.findall(r"\.([ABCD])\(([^)]+)\)", block):
            if net in sources:
                x, y, z = coords[cell]
                sinks[sources[net]].add((x, y, "IMUX", 4*z + "ABCD".index(axis)))
    return checked(decode((folder / "top.bin").read_bytes())), inputs, sinks


idle = image(ROOT.parent / "ag32-large-top-outputs-2026-12-14/supra/L100-idle/image.bin.gz")


def enables(raw):
    return {(i-8, j) for i in range(8, 121) for j in range(8) if (raw[i] ^ idle[i]) & (1 << j)}


def selected(raw, x, y, family, n):
    width, count = (10, 6) if family == "RMUX" else (12, 4)
    result = []
    for k in range(width):
        i, mask = fields[x, y, f"CFG_{family}{n//count}", n % count * width + k]
        if raw[i] & mask:
            result.append(k)
    return result


def pad_state(raw, site):
    x, y, z = site
    if (x, y) == (14, 13):
        # The two X14 slots straddle configuration columns outside pips_io.
        start = {0: 545, 2: 2169}[z]
        return [bool(raw[8 + start + offset] & mask)
                for offset, mask in [(0, 64), (1, 128), (464, 64), (465, 128)]]
    width = 4 if y in (0, 13) else 6
    cx, offset = (x, 0)
    if y == 13:
        cx = x - 1
    if y == 0:
        cx, offset = {1: (1, 27), 6: (2, 9), 7: (1, 0), 8: (2, 0)}.get(x, (x - 1, 0))
    state = []
    for g in range(z, 4*width, width):
        group = []
        for k in range(7):
            i, mask = fields[cx, y, f"CFG_IOMUX{g//6}", 7*(g % 6) + k]
            if raw[i + offset] & mask:
                group.append(k)
        state.append(group)
    return state


controls = {d.name: vendor_control(d) for d in SUPRA.glob("*-*") if (d / "top.bin").exists()}
assert len(controls) == 12
direct, relative = defaultdict(set), defaultdict(set)
data = json.loads(zlib.decompress((DB / "sel_edge_pairs.agdb").read_bytes()[11:]))
for (_, x, y, family, n, src, sx, sy, m), (_, a, b) in data["datasets"]["clean_edge"]:
    if family in ("RMUX", "IMUX") and src in ("RMUX", "InputMUX", "OMUX", "BufMUX"):
        direct[x, y, family, n, a, b].add((sx, sy, src, m))
        relative[family, n, a, b].add((sx-x, sy-y, src, m))
del data
counts = Counter()
lanes = {}
for x, y, z, byte, bit, mux, dx, dy, n, a, b, name, trace in json.loads((ROOT / "traces.json").read_text()):
    site = x, y, z
    raw, inputs, sinks = controls[name]
    assert site in inputs and tuple(trace[0][:4]) in sinks[site], site
    assert trace[-1] == [dx, dy, "RMUX", n, a, b]
    assert site not in lanes and mux // 2 == z
    for hop in trace:
        assert selected(raw, *hop[:4]) == hop[4:], (site, hop)
    chain = trace[1:]
    if y == 13:
        chain.append([x, y, "InputMUX", mux])
    for hop, src in zip(trace, chain):
        candidates = direct[tuple(hop)]
        mode = "direct"
        if not candidates:
            candidates = {(hop[0]+i, hop[1]+j, f, m) for i, j, f, m in relative[tuple(hop[2:])]}
            mode = "relative"
            if site == (0, 3, 2):
                assert candidates == {(1, 3, "RMUX", k) for k in (46, 52)}, candidates
                candidates = {c for c in candidates if len(selected(raw, *c)) == 2}
                mode = "active"
        assert candidates == {tuple(src[:4])}, (site, hop, candidates)
        counts[mode] += 1
    if y == 0:
        assert dx == x and 1 <= dy <= 4 and (a, b) == ((5+dy) % 7, 8 + (dy > 1))
    elif y != 13:
        assert abs(dx-x) == 1 and dy == y and b == 7 and a % 2 == z % 2
    state = pad_state(raw, site)
    assert state == ([False, True, False, True] if (x, y) == (14, 13) else [[6], [6], [], []]), (site, state)
    lanes[site] = (byte, bit), f"X{x}Y{y}_InputMUX{mux:02}", trace[-1], state

assert set(lanes) == set(bonds("L64").values()) | set(bonds("L100").values())
assert len({tuple(l[2][:4]) for l in lanes.values()}) == len(lanes) == 79
assert [l[0] for l in lanes.values()] == sorted(set.union(*(enables(c[0]) for c in controls.values())))
for raw, inputs, _ in controls.values():
    assert enables(raw) == {lanes[s][0] for s in inputs}
    assert all(pad_state(raw, s) == lanes[s][-1] for s in inputs)
assert sum(len(inputs) for _, inputs, _ in controls.values()) == 281


# Independent anchors from the existing Q32 pad definitions.
tables = (DB.parents[1] / "src/q32/tables.rs").read_text()
known = re.findall(r"Pad \{ x: (\d+), y: (\d+), z: (\d+), .*?enable: \((\d+), (\d+)\)", tables)
known += re.findall(r"CornerPad \{ site: \((\d+), (\d+), (\d+)\), .*?enable: \((\d+), (\d+)\)", tables)
assert len(known) == 19
for entry in known:
    x, y, z, byte, bit = map(int, entry)
    assert lanes[x, y, z][0] == (byte, bit)
print("Verified 12 vendor controls and 79 traces.", dict(counts))


def affine_outputs(module, values, stages):
    # Each input is a distinct variable. Bit zero is the constant term.
    # Prove each placed truth table affine before composing its expressions.
    # Shift by 128 bits at each sampling edge so terms from distinct
    # cycles cannot cancel. These projects have at most 78 variables.
    clock = module["cells"]["clock"]["connections"]["CLK"] if stages else []
    expected_ffs = stages * len(values)
    pending = {}
    for cell in module["cells"].values():
        if cell["type"] != "GENERIC_SLICE":
            continue
        registered = int(cell["parameters"]["FF_USED"], 2)
        if registered:
            assert registered == 1 and cell["connections"]["CLK"] == clock
            expected_ffs -= 1
        table = int(cell["parameters"]["INIT"], 2)
        bias = table & 1
        mask = sum(1 << i for i in range(4) if ((table >> (1 << i)) & 1) != bias)
        for row in range(16):
            assert ((table >> row) & 1) == (bias ^ ((row & mask).bit_count() & 1))
        out, = cell["connections"]["Q" if registered else "F"]
        assert not cell["connections"]["F" if registered else "Q"]
        assert out not in values and out not in pending
        pending[out] = registered, bias, [wire for i, wire in enumerate(cell["connections"]["I"]) if mask & (1 << i)]
    assert expected_ffs == 0
    while pending:
        ready = [out for out, (_, _, wires) in pending.items() if all(w in values for w in wires)]
        assert ready, "cycle or undriven slice input"
        for out in ready:
            registered, value, wires = pending.pop(out)
            for wire in wires:
                value ^= values[wire]
            values[out] = value << (128 * registered)
    return values


errors = (ROOT / "rejections.log").read_text().splitlines()
assert len(errors) == 16 and all("Error: the fabric did not build" in line for line in errors)
assert {tuple(line.split()[:2]) for line in errors} == {
    (pkg, mode) for pkg in ("L64", "L100") for mode in (
        "input-clock", "bidirectional", "tristate", "duplicate", "outside", "gap", "unassigned", "wrong-port")}
idle_states = {site: pad_state(idle, site) for site in lanes}
idle_count = 0
projects = zipfile.ZipFile(ROOT / "projects.zip")
names = set()
for pkg, count in (("L64", 49), ("L100", 78)):
    pins = bonds(pkg)
    assert len(pins) == count
    groups = {"all": list(pins), "even": list(pins)[::2], "odd": list(pins)[1::2]}
    groups.update({prefix + name: wanted for prefix in ("sample-", "pipe-")
                   for name, wanted in groups.items()})
    groups.update({pin[4:]: [pin] for pin in pins})
    for name, wanted in groups.items():
        key = f"{pkg}-{name}/"
        names.add(key)
        stages = 2 if name.startswith("pipe-") else int(name.startswith("sample-"))
        name = name.split("-")[-1]
        outputs = [p for p in pins if p not in wanted]
        if len(wanted) == 1:
            outputs = ["PIN_30" if wanted != ["PIN_30"] else "PIN_31"]
        expected = [("i" + p[4:], p) for p in wanted] + [("q" + p[4:], p) for p in outputs]
        assignments = [tuple(line.split()[1:]) for line in projects.read(key + "board.pcf").decode().splitlines()]
        assert assignments == expected
        request = json.loads(projects.read(key + "request.json"))
        seed = {"L100-sample-all/": 2, "L100-sample-even/": 4}.get(key, 1)
        assert request["device"] == "AGRV2K" + pkg and request["seed_waves"] == [[seed]]
        if stages == 2:
            assert request["sysclk_mhz"] == 10 and b"PASS at 10.00 MHz" in projects.read(key + "build.log")
        assert b"0 unmapped" in projects.read(key + "build.log")
        raw = checked(projects.read(key + "fabric.bin"))
        assert enables(raw) == {lanes[pins[p]][0] for p in wanted}
        unused = set(lanes) - {pins[p] for _, p in assignments}
        idle_count += len(unused)
        assert all(pad_state(raw, site) == idle_states[site] for site in unused), key
        module = json.loads(projects.read(key + "top.validated-routed.json"))["modules"]["top"]
        variables = [1 << (i+1) for i in range(len(wanted))]
        values, sinks = {}, []
        for port, pin in assignments:
            x, y, z = site = pins[pin]
            pad, = [c for k, c in module["cells"].items() if k.endswith("." + port) and c["type"] == "GENERIC_IOB"]
            direction = "I" if pin in wanted else "O"
            assert pad["attributes"]["NEXTPNR_BEL"] == f"X{x}Y{y}_{direction}PAD{z}"
            if pin in outputs:
                sinks.append(pad["connections"]["I"][0])
                continue
            bit, = pad["connections"]["O"]
            assert bit not in values
            values[bit] = variables[wanted.index(pin)]
            _, root, hop, state = lanes[site]
            dx, dy, _, n, a, b = hop
            route, = {net["attributes"]["ROUTING"] for net in module["netnames"].values()
                      if net["bits"] == [bit] and "ROUTING" in net["attributes"]}
            edges = [pip.split(".") for pip in route.split(";")[1::3] if pip]
            assert [dst for src, dst in edges if src == root] == [f"X{dx}Y{dy}_RMUX{n:02}"]
            assert selected(raw, *hop[:4]) == [a, b] and pad_state(raw, site) == state, (key, site)
        values = affine_outputs(module, values, stages)
        variables = [v << (128 * stages) for v in variables]
        if name == "all":
            dout, = module["cells"]["mcu_h0"]["connections"]["DOUT"]
            assert values[dout] == sum(variables)
        elif len(wanted) == 1:
            assert values[sinks[0]] == variables[0] ^ 1
        else:
            for i, wire in enumerate(sinks):
                assert values[wire] == variables[i % len(wanted)] ^ variables[(i+1) % len(wanted)]
        fixture = {"L64-even/": "l64-inputs", "L100-all/": "l100-inputs", "L64-pipe-all/": "l64-sampled"}.get(key)
        if fixture:
            sha = FIXTURES / fixture / "fabric.sha256"
            assert hashlib.sha256(raw).hexdigest() == sha.read_text().strip()
assert idle_count == 10058
assert len(names) == 145 and {p.split("/")[0] + "/" for p in projects.namelist()} == names
print(f"Verified {len(names)} images, receiver entries and placed logic.")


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
    print("All 145 images reproduced.")
