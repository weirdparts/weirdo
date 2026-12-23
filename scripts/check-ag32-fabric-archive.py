#!/usr/bin/env python3
"""Build RAM and larger-package regression designs with the packaged compiler."""
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile

fixtures = Path(__file__).resolve().parents[1] / "crates/weird-agrv2k/tests/fixtures/fabric"


def check_clock_pairs(engine, environment, work):
    fixture = fixtures / "dual-pin-burst"
    request = json.loads((fixture / "request.json").read_text())
    hashes = json.loads((fixture / "pairs.json").read_text())
    assert len(set(hashes.values())) == 20
    for first in range(5):
        for second in range(5):
            if first == second:
                continue
            pair = f"{first}{second}"
            design = work / f"dual-pair-{pair}"
            design.mkdir()
            shutil.copyfile(fixture / "divider.v", design / "top.v")
            shutil.copyfile(fixture / "board.pcf", design / "board.pcf")
            selected = dict(request, directory=str(design), seed_waves=[[1]],
                            pin_clock_buffer=first, pin_clock2_buffer=second)
            path = design / "request.json"
            path.write_text(json.dumps(selected))
            subprocess.run([str(engine), "build", str(path)], env=environment, check=True, timeout=300)
            assert hashlib.sha256((design / "fabric.bin").read_bytes()).hexdigest() == hashes[pair], pair
    print("PASS: all 20 ordered PIN21 and IO5 clock buffer pairs")


archive = Path(sys.argv[1]).resolve()
with tempfile.TemporaryDirectory(prefix="ag32-archive-") as temporary:
    work = Path(temporary)
    with tarfile.open(archive) as package:
        package.extractall(work, filter="data")
    engine, = work.glob("ag32-fabric-*/bin/ag32-fabric")
    environment = {k: v for k, v in os.environ.items()
                   if not k.startswith(("AGRV2K_", "AG32_FABRIC_", "NPR_", "NEXTPNR_"))}
    capabilities = json.loads(subprocess.check_output([str(engine), "--capabilities"], env=environment))
    assert capabilities["pin_clock"] == {
        "single_clock_buffers": [0, 1, 2, 3, 4],
        "gated_buffers": [0, 1, 2, 3, 4],
        "device": "AGRV2KQ32", "pin": 21, "registered_enable_pin": 5, "combinational_enable_pin": 5,
        "max_hz": 6_000_000, "logic_tiles": 132, "sdp18_site": "X13Y4_BRAM", "split18_system_hz": 10_000_000, "second_pin": 5, "independent_clock_buffers": [0, 1, 2, 3, 4], "max_clock_domains": 3, "second_max_hz": 7_500_000,
        "max_common_arrays": 4, "max_split_arrays": 4, "per_site_clock_order": True,
        "external_ram_sites": [f"X13Y{y}_BRAM" for y in range(1, 5)],
    }
    assert capabilities["top_outputs"] == {
        "AGRV2KL64": [*range(14, 18), *range(20, 32)],
        "AGRV2KL100": [*range(23, 27), *range(29, 49)],
    }
    assert capabilities["large_left_outputs"] == {
        "AGRV2KL64": [33, 34, 35, 36],
        "AGRV2KL100": [51, 52, 53, 54],
    }
    assert capabilities["fixed_inputs"] == capabilities["fixed_outputs"]
    assert capabilities["dynamic_outputs"] == capabilities["fixed_outputs"]
    assert capabilities["bidirectional"] == capabilities["fixed_inputs"]
    assert capabilities["fixed_outputs"] == {
        "AGRV2KL64": [2, *range(8, 12), *range(14, 18), *range(20, 32), *range(33, 48),
                       *range(49, 60), 61, 62],
        "AGRV2KL100": [*range(1, 6), 7, *range(15, 19), *range(23, 27), *range(29, 49),
                        *range(51, 73), *range(76, 94), *range(95, 99)],
    }
    check_clock_pairs(engine, environment, work)
    for profile in ["masked18", "maskedinit18", "sdp18", "core-sdp18", "core-inferred18", "sdpmask18", "sdpmaskinit18", "twowrite18", "twowrite18-reverse",
                    "writefirst18", "hold18", "l64-padfree", "l100-padfree", "l48-left-quad", "l48-left-complement", "l64-top-pair", "l100-top-pair",
                    "l64-top-bank", "l100-top-bank", "l64-mixed-bank", "l100-mixed-bank",
                    "l64-left-complement", "l100-left-complement", "l64-ring", "l100-ring",
                    "l64-inputs", "l100-inputs", "l64-sampled", "l64-bidir", "l100-tristate",
                    "q32-pin-all", "q32-gate-all", "q32-pin-auto", "pin-sdp18", "gate-sdp18", "pin-always18",
                    "pin-split18", "gate-split18", "pin-reverse-split18", "gate-reverse-split18",
                    "dual-pin-read", "dual-pin-write", "dual-pin-registers", "dual-pin-burst",
                    *(f"dual-site-y{y}-{port}" for y in range(1, 4) for port in ("write", "read")),
                    "bank-14", "bank-123", "bank-1234", "bank-gate-1234",
                    *(f"split-bank-{mode}" for mode in ("good", "reverse", "gate", "sysread")),
                    "mixed-sys-12", "mixed-sys-1234", "mixed-gate-2143", "mixed-dual-1234",
                    "mixed-fan-123", "mixed-fold-123", "tri-counter", "tri-forward", "tri-reverse"]:
        fixture = fixtures / profile
        design = work / profile
        design.mkdir()
        request = json.loads((fixture / "request.json").read_text())
        files = request["sources"] + ([request["constraints"]] if request.get("constraints") else [])
        for name in files:
            shutil.copyfile(fixture / name, design / name)
        request["directory"] = str(design)
        (design / "request.json").write_text(json.dumps(request))
        subprocess.run([str(engine), "build", str(design / "request.json")],
                       env=environment, check=True, timeout=300)
        if profile.startswith("tri-"):
            assert "independent PIN21, PIN5 and 10 MHz system clocks" in (design / "build.log").read_text()
        if profile == "dual-pin-burst":
            assert "independent PIN5 burst limit = 7500000 Hz" in (design / "build.log").read_text()
        image = (design / "fabric.bin").read_bytes()
        assert len(image) == 99944
        assert hashlib.sha256(image).hexdigest() == (fixture / "fabric.sha256").read_text().strip(), profile
        variants = [(0, request, image)]
        if profile in ("q32-pin-all", "q32-gate-all", "bank-1234"):
            for buffer in range(1, 5):
                alternate = work / f"{profile}-buffer{buffer}"
                alternate.mkdir()
                for name in files:
                    shutil.copyfile(fixture / name, alternate / name)
                selected = dict(request, directory=str(alternate), pin_clock_buffer=buffer)
                (alternate / "request.json").write_text(json.dumps(selected))
                subprocess.run([str(engine), "build", str(alternate / "request.json")],
                               env=environment, check=True, timeout=300)
                actual = (alternate / "fabric.bin").read_bytes()
                digest = (fixture / f"buffer{buffer}.sha256").read_text().strip()
                assert hashlib.sha256(actual).hexdigest() == digest, (profile, buffer)
                variants.append((buffer, selected, actual))
        if profile in ("q32-gate-all", "bank-gate-1234", "mixed-gate-2143"):
            # Keep the seed fixed. Only the selected gate bit and CRC may change.
            for buffer, selected, registered in variants:
                direct = work / f"{profile}-combinational{buffer}"
                direct.mkdir()
                for name in files:
                    shutil.copyfile(fixture / name, direct / name)
                config = dict(selected, directory=str(direct), pin_clock_enable_mode="combinational")
                (direct / "request.json").write_text(json.dumps(config))
                subprocess.run([str(engine), "build", str(direct / "request.json")],
                               env=environment, check=True, timeout=300)
                expected = bytearray(registered[:-4])
                mode = 8 + 66170 + 696 * buffer
                assert expected[mode] & 0x10
                expected[mode] &= ~0x10
                actual = (direct / "fabric.bin").read_bytes()
                assert actual[:-4] == expected and actual[-4:] != registered[-4:], (profile, buffer)
                assert "PIN5 enable mode = combinational" in (direct / "build.log").read_text()
print("PASS: both IO5 gate modes across 132 logic tiles on all five PIN21 buffers")
print("PASS: registered and combinational gate differentials across logic, common and split RAM")
print("PASS: archive's bundled Yosys and engine reproduce masked, initialized masked, dual-port on processor and core clocks, initialized and uninitialized masked Port B, both dual-write priorities, write-first and no-change RAM, both pad-free larger packages, registered and combinational L48 left outputs, and the output pairs, mixed top and left banks, complementary left outputs, all 49 L64 and 78 L100 outputs, mixed directions, full input readback, registered samples, bidirectional readback, a tri-state output and 6 MHz PIN21 clocks across the Q32 logic tiles and both ports of X13Y4 RAM including an unconditional writer and independent system/PIN21 and PIN5/PIN21 clocks in either order, plus two isolated counters with stepped and 7.5 MHz burst IO5 and both clock orders at X13Y1 through X13Y3 and two to four simultaneous PIN21 RAMs, including four with system or PIN5 clocks in either order and mixed orders across sites")
