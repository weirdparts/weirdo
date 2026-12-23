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


def check_edges(name):
    gaps = capture(name)
    if name.startswith("q32-pin-all"):
        pattern, edges = [132], 775
    elif name.startswith("bank"):
        pattern, edges = [448] + [8] * 63 + [72], 6500
    elif name == "negative4":
        pattern, edges = [1024], 100
    elif name.startswith("split"):
        pattern, edges = [8] * 63 + [136, 384], 6500
    else:
        pattern, edges = [1], 102400
    assert len(gaps) == edges - 1, name
    for i, delta in enumerate(gaps):
        assert abs(delta - pattern[i % len(pattern)] * 1000 / 6) <= 5, (name, i, delta)
    print(name, edges, "edges", flush=True)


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
    if name.startswith("q32-pin-all"):
        sites = TILES
    elif name.startswith(("bank", "split", "negative")):
        sites = RAM
    else:
        sites = [(19, 12, 0)]
    for x, y, port in sites:
        selected = [s for s in range(6) for i, mask in [SEAMS[x, y, 6*port+s]] if raw[i] & mask]
        expected = 5 if name.startswith(("split", "negative")) and port == 1 else n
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
    n = int(name[-1])
    image = z.read(name + "/fabric.bin")
    req = json.loads(z.read(name + "/request.json"))
    assert req["pin_clock_buffer"] == n and req["pin_clock_hz"] == 6_000_000
    assert f"physical buffer = {n}" in z.read(name + "/build.log").decode()
    startup = z.read(name + "/startup.log")
    assert b"50494e43" in startup
    if name + "/cli.log" in z.namelist():
        assert f"PIN21 clock buffer {n}".encode() in startup
    else:
        assert hashlib.sha256(image).hexdigest().encode() in startup
    check_image(image, name, n)
    check_edges(name)
    if len(sys.argv) > 1:
        replay(z, name, req, image)


# Check the first run separately. Its four long gaps preclude a timing pass.
original = capture("paused4")
assert len(original) == 774
assert [gap for gap in original if abs(gap - 22000) > 4] == [390996, 508824, 86168, 474744]
expected = {f"{kind}{n}" for kind in ("div", "q32-pin-all", "bank-1234", "split")
            for n in range(1, 5)} | {"cli4", "negative4"}
with ZipFile(ROOT / "projects.zip") as z:
    assert {path.split("/")[0] for path in z.namelist() if path.endswith("/fabric.bin")} == expected
    assert b"lacks PIN21 buffer 1" in z.read("compatibility/old1.log")
    assert b"Fabric image:" in z.read("compatibility/default0.log")
    for name in ["baddual1", "badgate3"]:
        assert b"require buffer 0" in z.read(f"compatibility/{name}.log")
    assert b"buffer must be" in z.read("compatibility/bad5.log")
    # Only the physical buffer differs between these CLI inputs.
    assert len({z.read(f"split{n}/top.v") for n in range(1, 5)}) == 1
    assert len({re.search(rb"fabric-[0-9a-f]+/fabric.bin", z.read(f"split{n}/cli.log"))[0]
                for n in range(1, 5)}) == 4
    assert z.read("negative4/top.v") == z.read("split4/top.v").replace(
        b"expected2 <= pattern(ra2) ^ 18'h2a379;", b"expected2 <= pattern(ra2) ^ 18'h2a378;")
    for name in sorted(expected):
        check(z, name)
