"""Check the raw D4 traces and optionally rebuild the source images."""
from pathlib import Path
from zipfile import ZipFile
import csv
import gzip
import hashlib
import json
import re
import struct
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parent
if not __debug__:
    sys.exit("Run with assertions enabled")


def capture(name):
    # Reconstruct every CSV line from 4 ns sample deltas. The last row
    # repeats the level at capture end, so it is not an edge.
    raw = gzip.decompress((ROOT / "captures" / (name + ".bin.gz")).read_bytes())
    initial = raw[32]
    assert initial in (0, 1)
    digest = hashlib.sha256(f"Time [s],Channel 4\n0.000000000,{initial}\n".encode())
    deltas = [4 * n for n, in struct.iter_unpack("<I", raw[33:])]
    t = 0
    for i, n in enumerate(deltas, 1):
        assert n > 0
        t += n
        level = initial ^ (min(i, len(deltas) - 1) % 2)
        digest.update(f"{t // 10**9}.{t % 10**9:09d},{level}\n".encode())
    assert digest.digest() == raw[:32], name
    return deltas[1:-1]


for name, digest in json.loads((ROOT / "manifest.json").read_text()).items():
    assert hashlib.sha256((ROOT / name).read_bytes()).hexdigest() == digest, name
baseline = ROOT.parent / "ag32-read-policy-release-2026-12-10/managed/wbig12/rounds.txt"
assert (ROOT / "rounds.txt").read_text().split() == baseline.read_text().split()

DB = ROOT.parents[4] / "crates/weird-agrv2k/data/chipdb"
with (DB / "pips_full.csv").open() as f:
    SEAMS = {(int(x), int(y), int(s)): (8 + int(byte), int(mask))
             for x, y, mux, s, byte, mask in csv.reader(f) if mux == "CFG_SEAMMUX"}
TILES = [(x, y, 0) for x in range(1, 21) if x != 13
         for y in range(1, 5 if x < 13 else 13)]
RAM = [(13, y, port) for y in range(1, 5) for port in (0, 1)]
assert len(TILES) == 132
ROWS = []
for filename in ["q32_pin21_clock_entry.csv", "q32_pin21_clock_alternates.csv"]:
    with (DB / filename).open() as f:
        ROWS.extend(csv.DictReader(f))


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


def transitions(name, total):
    # One-based gated rising edges on which IO14 must change.
    if name.startswith("div"):
        return range(1, total + 1)
    if name.startswith("q32-gate-all"):
        return range(132, total + 1, 132)
    # Model the probe assuming all four RAMs return every expected word.
    # Both the comparison and marker are registered for one cycle.
    split = name.startswith("split")
    passed = 0
    edges = []
    for step in range(total - 1):
        phase = step % 1024
        compare = phase < 512 if split else phase >= 512
        marker = phase // 8 == (80 if split else 8)
        if compare or marker:
            passed += 1
            if passed % 8 == 0:
                edges.append(step + 2)
    return edges


def check_edges(name):
    bursts = [[]]
    for delta in capture(name):
        if delta > 10_000_000:
            bursts.append([])
        else:
            bursts[-1].append(delta)
    counts = [len(b) + 1 for b in bursts]
    print(name, counts, flush=True)
    direct = name.endswith("c")
    release = 65537 if direct else 0
    edges = transitions(name, release + 102400)
    expected = [[e for e in edges if e < release],
                [e for e in edges if e == release],
                [e for e in edges if e > release]]
    assert counts == [len(group) for group in expected if group], name
    for i, delta in enumerate(bursts[-1]):
        cycles = expected[-1][i+1] - expected[-1][i]
        assert abs(delta - cycles * 1000 / 6) <= 5, (name, i, delta)
    if direct:
        # The USB bit-bang burst can pause between packets.
        for i, delta in enumerate(bursts[0]):
            cycles = expected[0][i+1] - expected[0][i]
            assert delta >= cycles * 1000 / 6 - 8, (name, i, delta)
        if name.startswith("div"):
            assert min(bursts[0]) >= 164
            assert sum(n in (164, 168) for n in bursts[0]) > 65000


CRC = []
for n in range(256):
    c = n << 24
    for _ in range(8):
        c = ((c << 1) ^ (0x04c11db7 if c >> 31 else 0)) & 0xffffffff
    CRC.append(c)


def check_image(raw, name, n):
    assert len(raw) == 99_944 and raw[:8] == bytes.fromhex("402000010000ffff")
    crc = 0xffffffff
    for b in raw[:-4]:
        crc = ((crc << 8) ^ CRC[(crc >> 24) ^ b]) & 0xffffffff
    assert crc ^ 0xffffffff == int.from_bytes(raw[-4:], "big")
    payload = raw[8:]
    vendor = ROOT.parent / f"ag32-clock-buffers-2026-12-09/buffer{n}"
    reference = (vendor / f"buffer{n}-raw.bin").read_bytes()[8:]
    # Recover the selected route backwards from its unique final mux.
    wire = f"X22Y4_IOMUX{2*n:02}"
    seen = set()
    for _ in range(9):
        rows = [r for r in ROWS if r["destination"] == wire]
        wire, = {r["source"] for r in rows}
        for r in rows:
            i, mask = int(r["byte"]), int(r["mask"])
            assert payload[i] & mask == reference[i] & mask == int(r["value"]) * mask
            seen.add((i, mask))
    assert wire == "X0Y1_InputMUX00" and len(seen) == 81
    for slot, gate in enumerate([67793, 68489, 69185, 70345, 71041]):
        for i, mask in [(66518 + 696*slot, 16), (66634 + 696*slot, 16), (gate, 4)]:
            assert payload[i] & mask == reference[i] & mask == mask * (slot == n)
    assert bool(payload[66170 + 696*n] & 16) == name.endswith("r")
    seed = [None, 42, 7, 1, 1][n]
    witness = decode((ROOT / f"native/gate{n}-{seed}.bin").read_bytes())[8:]
    with (DB / "q32_pin5_gate_alternates.csv").open() as f:
        gates = list(csv.DictReader(f))
    wire = f"X22Y4_IOMUX{2*n + 1:02}"
    for _ in range(4):
        rows = [r for r in gates if r["destination"] == wire]
        wire, = {r["source"] for r in rows}
        for r in rows:
            i, mask = int(r["byte"]), int(r["mask"])
            assert payload[i] & mask == witness[i] & mask == int(r["value"]) * mask
            seen.add((i, mask))
    assert wire == "X21Y3_BufMUX01" and len(seen) == 112
    if name.startswith("q32-gate-all"):
        sites = TILES
    elif name.startswith(("bank", "split")):
        sites = RAM
    else:
        sites = [(19, 12, 0)]
    for x, y, port in sites:
        selected = [s for s in range(6) for i, mask in [SEAMS[x, y, 6*port+s]] if raw[i] & mask]
        expected = 5 if name.startswith("split") and port == 1 else n
        assert selected == [expected], (name, x, y, port, selected)


def replay(z, name, req, image):
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        for path in ["top.v", "board.pcf"]:
            (root / path).write_bytes(z.read(name + "/" + path))
        req["directory"] = tmp
        if name + "/cli.log" in z.namelist():
            log = z.read(name + "/cli.log").decode()
            req["seed_waves"] = [[int(re.search(r"Fabric built with placement seed (\d+)", log)[1])]]
        path = root / "request.json"
        path.write_text(json.dumps(req))
        subprocess.run([sys.argv[1], "build", path], check=True, timeout=300)
        assert (root / "fabric.bin").read_bytes() == image, name


def check(z, name):
    n = int(name[-2])
    mode = "registered" if name.endswith("r") else "combinational"
    image = z.read(name + "/fabric.bin")
    req = json.loads(z.read(name + "/request.json"))
    assert req["pin_clock_buffer"] == n and req["pin_clock_hz"] == 6_000_000
    assert req["pin_clock_enable"] == 5
    assert req.get("pin_clock_enable_mode", "registered") == mode
    log = z.read(name + "/build.log").decode()
    assert f"physical buffer = {n}" in log and f"PIN5 enable mode = {mode}" in log
    startup = z.read(name + "/startup.log")
    assert b"50494e43" in startup
    if name + "/cli.log" in z.namelist():
        assert f"PIN21 clock buffer {n} and {mode} IO5 gating".encode() in startup
        cache = re.search(rb"fabric-[0-9a-f]+/fabric.bin", z.read(name + "/cli.log"))[0]
        assert cache in startup
    assert hashlib.sha256(image).hexdigest().encode() in startup
    check_image(image, name, n)
    check_edges(name)
    if len(sys.argv) > 1:
        replay(z, name, req, image)


with ZipFile(ROOT / "projects.zip") as z:
    for n in (1, 4):
        old = f"old{n}" + ("r" if n == 1 else "c")
        assert f"lacks IO5 gating on PIN21 buffer {n}".encode() in z.read(f"compatibility/{old}.log")
    assert b"Fabric image:" in z.read("compatibility/old0r.log")
    assert b"requires buffer 0" in z.read("compatibility/dual2r.log")
    assert b"buffer must be" in z.read("compatibility/bad5r.log")
    caches = set()
    for n in range(1, 5):
        for kind in ("div", "q32-gate-all", "bank" if n % 2 else "split"):
            prefix = kind + str(n)
            for mode in ("r", "c"):
                name = prefix + mode
                check(z, name)
                if kind in ("bank", "split"):
                    log = z.read(name + "/cli.log")
                    caches.add(re.search(rb"fabric-[0-9a-f]+/fabric.bin", log)[0])
            assert z.read(prefix + "r/top.v") == z.read(prefix + "c/top.v")
            if kind in ("div", "q32-gate-all"):
                # Identical placement seeds isolate the mode selector.
                registered = z.read(prefix + "r/fabric.bin")
                direct = z.read(prefix + "c/fabric.bin")
                expected = bytearray(registered[:-4])
                expected[8 + 66170 + 696*n] &= ~0x10
                assert direct[:-4] == expected and registered[-4:] != direct[-4:]
    assert len(caches) == 8
