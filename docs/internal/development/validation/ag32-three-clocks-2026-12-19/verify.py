"""Check the raw D4 traces and optionally rebuild the source images."""
from pathlib import Path
from zipfile import ZipFile
from itertools import accumulate
from bisect import bisect_left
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


def groups(edges, threshold):
    out = [[edges[0]]]
    for start, end in zip(edges, edges[1:]):
        if end - start >= threshold:
            out.append([])
        out[-1].append(end)
    return out


def check_overlap(gaps):
    # The output is a combinational AND. Boundaries may truncate pulses.
    # Inside each window the three counters have distinct time scales.
    assert len(gaps) == 5295
    windows = groups(list(accumulate(gaps, initial=0)), 180_000)
    assert len(windows) == 66
    complete = 0
    for window in windows:
        assert len(window) % 2 == 0 and window[-1] - window[0] <= 204_804
        trains = groups(window, 20_000)
        assert 2 <= len(trains) <= 4
        for a, b in zip(trains, trains[1:]):
            # 256 IO5 cycles off plus packet delay and clipping by PIN21.
            assert 34_120 <= b[0] - a[-1] <= 37_400
        for train in trains:
            assert len(train) % 2 == 0
            assert all(b - a in (1332, 1336) for a, b in zip(train[1:-1], train[2:-1]))
            complete += len(train) >= 24
    assert complete >= 160
    # A host pause may omit whole windows. The first edge can be delayed
    # by up to one IO5 half-cycle and half of a PIN21 output period.
    for a, b in zip(windows, windows[1:]):
        delta = b[0] - a[0]
        periods = round(delta / 409_600)
        assert periods >= 1 and abs(delta - periods * 409_600) < 37_400
    print("overlap20", len(windows), "system windows,", complete, "long pulse trains")


def check_edges(name):
    gaps = capture(name)
    if name == "overlap20":
        return check_overlap(gaps)
    if name.startswith("counter"):
        # The system counter runs through both bursts. The first and last
        # isolated edges determine its period. Remove exactly one per tick.
        edges = list(accumulate(gaps, initial=0))
        count = len(edges) - 51200 - 65536
        assert count >= 20 and min(gaps[0], gaps[-1]) > 50_000_000
        period = edges[-1] / (count - 1)
        assert abs(period / 52_428_800 - 1) < 0.0001
        for index in range(count):
            target = index * period
            pos = bisect_left(edges, target)
            edge, = [e for e in edges[max(0, pos-1):pos+1] if abs(e - target) <= 8]
            edges.remove(edge)
        print(name, count, "system transitions, period", round(period, 1), "ns")
        gaps = [b - a for a, b in zip(edges, edges[1:])]
        # 20,480 bytes of 0x55 give 102,400 rising edges on PIN21.
        # The probe divides only that input by two.
        assert len(gaps) == 51200 + 65536 - 1
        assert set(gaps[:51199]) <= {332, 336}
        assert gaps[51199] > 100_000_000
        burst = gaps[51200:]
        regular = [n for n in burst if n in (132, 136)]
        assert len(regular) > 0.995 * len(burst)
        assert abs(sum(regular) / len(regular) - 1000 / 7.5) < 0.02
        assert len(burst) - len(regular) == 255
        assert all(n in (132, 136, 196, 200, 204) or (i % 2048 == 0 and n > 204)
                   for i, n in enumerate(burst, 1))
        print(name, "51200 + 65536 transitions,", len(burst) - len(regular), "extended intervals")
    else:
        # 250 UART frames or 256 IO5 frames, each with 512 word matches and 8 marker increments.
        # With one deliberately incorrect word comparison, only the
        # marker changes the output, once every 1024 clocks.
        pattern = [1024] if name.startswith("negative") else [8] * 63 + [136, 384]
        reverse = name.startswith("reverse")
        assert len(gaps) == (250 if reverse else 256) * len(pattern) - 1, (name, len(gaps))
        for i, gap in enumerate(gaps):
            cycles = pattern[i % len(pattern)]
            if reverse:
                assert abs(gap - cycles * 1000 / 6) <= 7, (name, i, gap)
                continue
            # FTDI packets may extend a half cycle. The host may pause
            # between 2048-pulse blocks, exactly every two frames.
            if (i + 1) % (2 * len(pattern)) == 0:
                assert gap >= cycles * 1000 / 7.5 - 7
                continue
            extra = {8: 1, 136: 2, 384: 4, 1024: 8}[cycles]
            assert any(abs(gap - (cycles + j / 2) * 1000 / 7.5) <= 7
                       for j in range(extra + 1)), (name, i, gap)
        print(name, len(gaps) + 1, "transitions")


CRC = []
for n in range(256):
    c = n << 24
    for _ in range(8):
        c = ((c << 1) ^ (0x04c11db7 if c >> 31 else 0)) & 0xffffffff
    CRC.append(c)


def check_native(image, owned):
    # Independent Supra build of the overlapping three-counter circuit.
    root = ROOT / "native"
    native = decode((root / "top.bin").read_bytes())
    assert len(native) == len(image)
    netlist = gzip.decompress((root / "top_routed.v.gz").read_bytes()).decode()
    coords = {(cell, axis): int(v) for cell, axis, v in re.findall(
        r"defparam (\w+)\.coord_([xyz]) = (\d+);", netlist)}
    for name, width, buffer, expected in [
        ("a", 4, "clock_buffer", 2),
        ("b", 9, "second_buffer", 0),
        ("t", 12, "gclksw_gclk", 5),
    ]:
        assert tuple(coords[buffer, axis] for axis in "xyz") == (22, 4, expected)
        for bit in range(width):
            x, y = (coords[f"{name}_q_{bit}", axis] for axis in "xy")
            selected = [s for s in range(6) for i, mask in [SEAMS[x, y, s]] if native[i] & mask]
            assert selected == [expected], (name, bit, selected)
    for slot, gate in enumerate([67793, 68489, 69185, 70345, 71041]):
        for i, mask in [(66518 + 696*slot, 16), (66634 + 696*slot, 16), (gate, 4)]:
            assert (image[i+8] ^ native[i+8]) & mask == 0
    differences = sum(bool((image[i+8] ^ native[i+8]) & mask) for i, mask in owned)
    assert differences == 17
    print("Supra matched 25 register selectors and 15 controls,", differences, "route bit differences")


def check_image(raw, name, n, other):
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
            assert payload[i] & mask == mask * (slot in (n, other)), (name, slot, i)
    # Trace IO5 backwards on the corridor disjoint from PIN21.
    if n >= 3:
        mux = "X21Y4_OMUX04"
        sources = ["p10-1", "p01-1", "p02-1", "p03-1", "p04-1"]
    else:
        mux = "X21Y4_OMUX14"
        sources = ["p30-1", "p01-42", "p02-42", "p03-42", "p04-42"]
    witness = decode((ROOT.parent / f"ag32-dual-buffers-2026-12-19/native/{sources[other]}.bin").read_bytes())[8:]
    with (DB / "q32_pin5_clock_pairs.csv").open() as f:
        pairs = list(csv.DictReader(f))
    wire = f"X22Y4_IOMUX{2*other:02}"
    for hop in range(4):
        rows = [r for r in pairs if r["destination"] == wire and (hop or r["source"] == mux)]
        wire, = {r["source"] for r in rows}
        for r in rows:
            i, mask = int(r["byte"]), int(r["mask"])
            assert payload[i] & mask == witness[i] & mask == int(r["value"]) * mask
            seen.add((i, mask))
    assert wire == "X21Y3_BufMUX01" and len(seen) == 112
    if name.startswith(("counter", "matrix")):
        # Physical register tiles in the two winning placements.
        if name == "counter10" or name.startswith("matrix"):
            sites = [(16, 9, 0, n), (17, 9, 0, other), (16, 8, 0, 5), (15, 7, 0, 5)]
        else:
            sites = [(17, 9, 0, n), (17, 10, 0, other), (16, 9, 0, 5), (16, 8, 0, 5)]
    elif name == "overlap20":
        check_native(raw, seen)
        sites = [(16, 9, 0, n), (18, 10, 0, other), (17, 10, 0, 5)]
    else:
        sites = []
        copy, output = (other, n) if name.startswith("reverse") else (n, other)
        for y in range(1, 5):
            reader, writer = (copy, 5) if y % 2 else (output, copy)
            sites.extend([(13, y, 0, reader), (13, y, 1, writer)])
        # Require all three selectors on distinct logic tiles as well.
        selected = {}
        for (x, y, slot), (i, mask) in SEAMS.items():
            if x == 13 or not (1 <= x <= 20 and 1 <= y <= (4 if x < 13 else 12)):
                continue
            if (x, y) in [(20, 11), (20, 12)]:
                continue  # fixed processor taps
            if slot < 6 and raw[i] & mask:
                assert (x, y) not in selected
                selected[x, y] = slot
        assert set(selected.values()) == {n, other, 5}, (name, selected)
    for x, y, port, expected in sites:
        selected = [s for s in range(6) for i, mask in [SEAMS[x, y, 6*port+s]] if raw[i] & mask]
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
        cmd = [sys.argv[1], "build", path]
        if image is None:
            result = subprocess.run(cmd, capture_output=True, timeout=300)
            assert result.returncode and b"split18 asynchronous data crossing" in result.stderr + result.stdout
            assert not (root / "fabric.bin").exists()
            return
        subprocess.run(cmd, check=True, timeout=300)
        assert (root / "fabric.bin").read_bytes() == image, name


def check(z, name):
    n, other = map(int, name[-2:])
    image = z.read(name + "/fabric.bin")
    req = json.loads(z.read(name + "/request.json"))
    assert req.get("pin_clock_buffer", 0) == n
    assert req["pin_clock2_buffer"] == other and n != other
    assert req["pin_clock_hz"] == 6000000 and req["pin_clock2_hz"] == 7500000
    assert "pin_clock_enable" not in req
    log = z.read(name + "/build.log").decode()
    assert f"independent PIN5 physical buffer = {other}" in log
    startup = z.read(name + "/startup.log")
    assert b"50494e43" in startup and hashlib.sha256(image).hexdigest().encode() in startup
    assert "independent PIN21, PIN5 and 10 MHz system clocks" in log
    if name + "/cli.log" in z.namelist():
        assert f"independent PIN21 and IO5 clocks on buffers {n} and {other}".encode() in startup
        assert cache(z.read(name + "/cli.log")) in startup
    check_image(image, name, n, other)
    check_edges(name)
    if len(sys.argv) > 1:
        replay(z, name, req, image)


def cache(log):
    return re.search(rb"fabric-[0-9a-f]+/fabric.bin", log)[0]


with ZipFile(ROOT / "projects.zip") as z:
    names = "counter10 counter43 forward34 forward10 reverse01 reverse34 negative34 negative10 overlap20".split()
    for name in names:
        check(z, name)
    keys = [cache(z.read(name + "/cli.log")) for name in names if name + "/cli.log" in z.namelist()]
    assert len(set(keys)) == len(keys) == 5
    for pair in ("10", "34"):
        good = z.read("forward" + pair + "/top.v")
        assert good.replace(b"18'h18f3c", b"18'h18f3d") == z.read("negative" + pair + "/top.v")
    assert b"split18 admits only two clocks" in z.read("old42/cli.log")
    for i, src in enumerate(["clk", "clk2", "sys"]):
        for j, dst in enumerate(["clk", "clk2", "sys"]):
            if i == j:
                continue
            name = f"bad{i}{j}10"
            hdl = z.read(name + "/top.v").decode()
            assert f"@(posedge {src}) launch <= ~launch" in hdl
            assert f"@(posedge {dst}) sink <= launch" in hdl
            assert b"split18 asynchronous data crossing" in z.read(name + "/engine.log")
            if len(sys.argv) > 1:
                replay(z, name, json.loads(z.read(name + "/request.json")), None)
    with ZipFile(ROOT / "pairs.zip") as matrix:
        images = set()
        for n in range(5):
            for other in range(5):
                if n == other:
                    continue
                pair = f"{n}{other}"
                raw = matrix.read(pair + ".bin")
                check_image(raw, "matrix" + pair, n, other)
                images.add(hashlib.sha256(raw).digest())
                if pair == "10":
                    assert raw == z.read("counter10/fabric.bin")
                if sys.argv[2:] == ["--pairs"]:
                    req = json.loads(z.read("counter10/request.json"))
                    req.update(pin_clock_buffer=n, pin_clock2_buffer=other)
                    replay(z, "counter10", req, raw)
        assert len(images) == 20
print("PASS: 20 three-clock buffer pairs")
print("PASS: nine images, six rejected crossings and restored wbig12")
