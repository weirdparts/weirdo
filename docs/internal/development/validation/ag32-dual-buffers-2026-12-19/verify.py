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


def check_edges(name):
    gaps = capture(name)
    if name.startswith("div"):
        # 20,480 bytes of 0x55 give 102,400 rising edges on PIN21.
        # The probe divides only that input by two.
        assert len(gaps) == 51200 + 65536 - 1
        assert set(gaps[:51199]) <= {332, 336}
        assert gaps[51199] > 100_000_000
        burst = gaps[51200:]
        regular = [n for n in burst if n in (132, 136)]
        assert len(regular) > 0.995 * len(burst)
        assert abs(sum(regular) / len(regular) - 1000 / 7.5) < 0.02
        assert min(burst) >= 132
        print(name, "51200 + 65536 transitions,", len(burst) - len(regular), "extended intervals")
    else:
        # 256 frames, each with 512 word matches and 8 marker increments.
        # With one deliberately incorrect word comparison, only the
        # marker changes the output, once every 1024 clocks.
        pattern = [1024] if name.startswith("negative") else [8] * 63 + [136, 384]
        assert len(gaps) == 256 * len(pattern) - 1, (name, len(gaps))
        for i, gap in enumerate(gaps):
            cycles = pattern[i % len(pattern)]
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
    witness = decode((ROOT / f"native/{sources[other]}.bin").read_bytes())[8:]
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
    if name.startswith("div"):
        sites = [(19, 4, 0, n), (18, 5, 0, other)]
    else:
        sites = []
        for y in range(1, 5):
            # Port A reads, B writes. The first and third banks go the
            # other way on the round-trip probes.
            reader, writer = other, n
            if not name.startswith("read") and y % 2:
                reader, writer = n, other
            sites.extend([(13, y, 0, reader), (13, y, 1, writer)])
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
        subprocess.run([sys.argv[1], "build", path], check=True, timeout=300)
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
    if not name.startswith("div"):
        assert f"independent PIN21 and IO5 clocks on buffers {n} and {other}".encode() in startup
        assert cache(z.read(name + "/cli.log")) in startup
    check_image(image, name, n, other)
    check_edges(name)
    if len(sys.argv) > 1:
        replay(z, name, req, image)


def cache(log):
    return re.search(rb"fabric-[0-9a-f]+/fabric.bin", log)[0]


with ZipFile(ROOT / "projects.zip") as z:
    for a in range(5):
        for b in range(5):
            if a != b:
                check(z, f"div{a}{b}")
    names = ["read10", "read34", "read21", "read42", "read03"]
    names.extend(["mixed10", "mixed43", "negative43"])
    assert z.read("mixed43/probe.v").replace(b"18'h18f3c", b"18'h18f3d") == z.read("negative43/probe.v")
    for name in names:
        check(z, name)
    assert len({cache(z.read(name + "/cli.log")) for name in names}) == len(names)
    for pair in ("10", "21"):
        assert cache(z.read(f"compatibility/auto{pair}.log")) == cache(z.read(f"read{pair}/cli.log"))
    for pair in ("10", "42"):
        assert b"lacks independent PIN21 and IO5 buffers" in z.read(f"compatibility/old{pair}.log")
    for pair in ("22", "15"):
        assert b"distinct from buffer" in z.read(f"compatibility/bad{pair}.log")
    assert b"requires an independent IO5 clock" in z.read("compatibility/orphan02.log")
