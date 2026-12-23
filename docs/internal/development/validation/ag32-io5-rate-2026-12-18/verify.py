"""Check the raw D4 traces and optionally rebuild the CLI images."""
from pathlib import Path
from zipfile import ZipFile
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


def check_bursts(gaps):
    offset = 0
    for rate, edges in [(4, 65536), (6, 65536), (7.5, 262144)]:
        burst = gaps[offset:offset + edges - 1]
        nominal = 1000 / rate
        assert len(burst) == edges - 1 and min(burst) >= nominal - 4
        regular = [n for n in burst if abs(n - nominal) <= 4]
        assert len(regular) > 0.995 * len(burst)
        assert abs(sum(regular) / len(regular) - nominal) < 0.02
        assert gaps[offset + edges - 1] > 10_000_000
        print(rate, "MHz,", edges, "edges,", len(burst) - len(regular), "extended intervals")
        offset += edges
    # One isolated transition as Tigard releases the pin.
    assert len(gaps) == offset


def intervals(gaps, rate, pattern, start=0):
    # One USB boundary can extend a period by half an IO5 cycle.
    # The captures contain up to three such extensions per 384 clocks.
    for i, gap in enumerate(gaps):
        cycles = pattern[(i + start) % len(pattern)]
        extra = 0 if rate == 6 else (1 if cycles <= 136 else 3 if cycles == 384 else 8)
        if not any(abs(gap - (cycles + j * 0.5) * 1000 / rate) <= 7 for j in range(extra + 1)):
            return False
    return True


def ram(name, gaps):
    pattern = [8] * 63 + [136, 384]
    if name in ("overlap", "reverse"):
        # phase[15] masks the output only. Its edges can truncate the first
        # and last interval in each window. Check every interior interval.
        windows = [[]]
        rate, writer, count = (6, 7.5, 4) if name == "overlap" else (7.5, 6, 3)
        for gap in gaps:
            if gap > 1_000_000:
                windows.append([])
                assert abs(gap - 32768 * 1000 / writer) < 150_000
            else:
                windows[-1].append(gap)
        assert len(windows) == count
        for window in windows:
            assert abs(sum(window) - 32768 * 1000 / writer) < 150_000
            assert len(window) >= 24 * 65 and len(window) % 2 == 1
            assert 0 < window[0] <= 65000 and 0 < window[-1] <= 65000
            assert any(intervals(window[1:-1], rate, pattern, i) for i in range(65))
    elif name == "negative":
        assert len(gaps) == 255 and intervals(gaps, 7.5, [1024])
    else:
        frames, rate = (250, 6) if name == "write" else (256, 7.5)
        assert len(gaps) + 1 == frames * 65
        assert intervals(gaps, rate, pattern)
    print(name, len(gaps) + 1, "transitions")


def check_project(z, name, error=None):
    def read(f):
        return z.read(f"{name}/{f}")

    req = json.loads(read("request.json"))
    if error:
        assert error in read("result.log").decode()
    else:
        assert req["device"] == "AGRV2KQ32" and req["sysclk_mhz"] == 10 and req["hse_mhz"] == 8
        assert req["pin_clock_hz"] == 6000000 and req["pin_clock2_hz"] == 7500000
        assert req["timing_mhz"] is None and "pin_clock_enable" not in req
        assert read("board.pcf").decode().splitlines() == [
            "set_io pin_clock PIN_21", "set_io pin_clock2 PIN_5", "set_io probe_result PIN_14"]
        assert read("top.v").startswith(read("probe.v").rstrip())
        assert b"independent PIN5 burst limit = 7500000 Hz" in read("build.log")
        assert b", 0 unmapped" in read("build.log")
        assert b"0x20001020: 50494e43" in read("load.log")
        assert len(read("fabric.bin")) == 99944
        seed = int(re.search(rb"Fabric built with placement seed (\d+)", read("cli.log"))[1])
        assert any(seed in wave for wave in req["seed_waves"])
        req["seed_waves"] = [[seed]]
        if name == "toggle":
            fixture = ROOT.parents[4] / "crates/weird-agrv2k/tests/fixtures/fabric/dual-pin-burst"
            assert hashlib.sha256(read("fabric.bin")).hexdigest() == (fixture / "fabric.sha256").read_text().strip()
            check_bursts(capture(name))
        else:
            ram(name, capture(name))
    if len(sys.argv) < 2:
        return
    with tempfile.TemporaryDirectory() as tmp:
        target = Path(tmp)
        for f in ("top.v", "board.pcf"):
            (target / f).write_bytes(read(f))
        req["directory"] = tmp
        request = target / "request.json"
        request.write_text(json.dumps(req))
        build = subprocess.run([sys.argv[1], "build", request], capture_output=True, timeout=240)
        image = target / "fabric.bin"
        if error:
            assert build.returncode and not image.exists() and error in build.stderr.decode()
        else:
            assert not build.returncode and image.read_bytes() == read("fabric.bin"), name


if __name__ == "__main__":
    for f, digest in json.loads((ROOT / "manifest.json").read_text()).items():
        assert hashlib.sha256((ROOT / f).read_bytes()).hexdigest() == digest, f
    with ZipFile(ROOT / "projects.zip") as z:
        for name in ["toggle", "write", "read", "mixed", "negative", "overlap", "reverse"]:
            check_project(z, name)
        assert z.read("negative/probe.v") == z.read("mixed/probe.v").replace(b"18'h18f3c", b"18'h18f3d")
        for case, reason in [("pin-sdp18", "PIN5 clock source mismatch"),
                             ("dual-pin-registers", "pin_clock2_hz requires"),
                             ("gate-sdp18", "pin_clock2_hz requires")]:
            check_project(z, "bad-" + case, reason)
        assert b"lacks IO5 burst support" in z.read("cli-errors/old.log")
        for case in ["above", "unpaired"]:
            assert b"second_max_hz requires" in z.read(f"cli-errors/{case}.log")
    baseline = ROOT.parent / "ag32-read-policy-release-2026-12-10/managed/wbig12/rounds.txt"
    assert (ROOT / "rounds.txt").read_text().split() == baseline.read_text().split()
    log = (ROOT / "package.log").read_text()
    assert log.count("Fabric built with placement seed ") == 64 and "PASS:" in log
    print("PASS: seven CLI images, six refusals, 64 archive builds and wbig12 recovery")
