#!/usr/bin/env python3
"""Build the worked Rust examples on all five supported parts without hardware."""

import json
import os
import re
import shlex
import shutil
import subprocess
import tempfile
from pathlib import Path

GUIDES = Path(__file__).resolve().parents[1] / "docs/src/content/docs/hal"
WEIRDO = shutil.which(os.environ.get("WEIRDO", "weirdo"))
if not WEIRDO:
    raise SystemExit("Install weirdo or set WEIRDO to the CLI path.")
WEIRDO = Path(WEIRDO).resolve()


def blocks(page, language, heading=None):
    text = (GUIDES / f"{page}.md").read_text()
    if heading:
        text = text.split(f"### {heading}\n", 1)[1].split("\n### ", 1)[0]
    return re.findall(rf"^```{language}\n(.*?)^```$", text, re.M | re.S)


def project(parent, page, chip=None):
    command = shlex.split(blocks(page, "sh")[0].splitlines()[0])
    assert command[:2] == ["weirdo", "init"]
    if page == "d121":
        command[command.index("--chip") + 1] = chip
    elif chip == "ch32x035c8t6":
        # Cross-check the same portable examples on the LQFP48 catalog board.
        command[command.index("--board") + 1] = "ch32-pico"
    subprocess.run([WEIRDO, *command[1:]], cwd=parent, check=True)
    app = parent / command[2]
    if page == "diretta":
        config = app / "weird.toml"
        with config.open("a") as f:
            f.write("\n" + blocks(page, "toml")[0])
    return app


def build(app, name, source):
    print(f"Building {name}", flush=True)
    (app / "src/main.rs").write_text(source)
    result = subprocess.run([WEIRDO, "build"], cwd=app, check=True, stdout=subprocess.PIPE, text=True,
                            env=dict(os.environ, WEIRDO_OUTPUT="json-v1"))
    reports = [json.loads(line) for line in result.stdout.splitlines() if line.startswith("{")]
    (artifact,) = [report for report in reports if report["event"] == "artifact"]
    assert not artifact["manual_upload"], f"{name} can't be replaced over USB"


def check_ch32(parent, chip):
    app = project(parent, "logica", chip)
    blink, analog = blocks("logica", "rust")
    build(app, f"{chip} LED", blink)
    prefix, _ = blink.split("fn main()")
    build(app, f"{chip} analog", prefix + analog)
    app = project(parent, "embassy", chip)
    (echo,) = blocks("embassy", "rust")
    build(app, f"{chip} Embassy USB and LED", echo)


def check_d121(parent, chip):
    app = project(parent, "d121", chip)
    template = (app / "src/main.rs").read_text()
    button, analog, pwm = blocks("d121", "rust")
    build(app, f"{chip} button", button)
    prefix, _ = button.split("    use weird_hal::")
    _, panic = button.split("#[panic_handler]")
    for name, snippet in [("analog", analog), ("PWM", pwm)]:
        build(app, f"{chip} {name}", prefix + snippet + "}\n\n#[panic_handler]" + panic)

    helper, bus, read, spi = blocks("d121-buses", "rust")
    prefix, rest = template.split("    loop {", 1)
    _, panic = rest.split("#[panic_handler]")
    build(app, f"{chip} I2C", prefix + bus + read + "}\n" + helper + "\n#[panic_handler]" + panic)
    build(app, f"{chip} SPI", prefix + spi + "    loop {" + rest)


def check_ag32(parent):
    app = project(parent, "diretta")
    (program,) = blocks("diretta", "rust")
    build(app, "Diretta timer and GPIO", program)
    (reset,) = blocks("processor", "rust")
    prefix, rest = program.split("    let mut lights")
    build(app, "Diretta reset flags", prefix + reset + "    let mut lights" + rest)
    config = app / "weird.toml"
    original = config.read_text()
    for bus, heading in [("I2C", "Read a sensor over I2C"), ("SPI", "Read a device over SPI")]:
        (circuit,) = blocks("ag32", "toml", heading)
        setup, indicator = blocks("ag32", "rust", heading)
        config.write_text(original + "\n" + circuit)
        source = program.replace("let mut on", setup + "let mut on")
        source = source.replace("lights.set(0, on);", indicator)
        assert setup in source and indicator in source
        build(app, f"Diretta {bus}", source)

    config.write_text(original + "\n" + blocks("verilog", "toml")[0])
    (app / "fabric").mkdir(exist_ok=True)
    (app / "fabric/edges.v").write_text(blocks("verilog", "verilog")[0])
    prefix = program.split("use weird_hal::chip::countdown")[0]
    board = program[program.index("#[allow(dead_code)]"):program.index("    let board")]
    panic = program[program.index("#[panic_handler]"):]
    build(app, "Diretta edge counter", prefix + board + blocks("verilog", "rust")[0] + "}\n" + panic)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="hal-guides-") as work:
        for part in ("ch32x035g8u6", "ch32x035c8t6", "ag32vf303kcu6", "d121bav", "d121bbv"):
            root = Path(work) / part
            root.mkdir()
            if part.startswith("d121"):
                check_d121(root, part)
            elif part.startswith("ch32"):
                check_ch32(root, part)
            else:
                check_ag32(root)
