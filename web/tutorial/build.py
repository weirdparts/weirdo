"""Regenerate the reviewed lessons with a local Weirdo CLI. Never opens USB."""
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
OUTPUT = HERE.parents[1] / "docs/src/lessons"
CLI = shutil.which(os.environ.get("WEIRDO", "weirdo"))
if not CLI:
    raise SystemExit("Set WEIRDO to the path of the built CLI.")

with tempfile.TemporaryDirectory() as tmp:
    manifest = {}
    for hz in (1, 2):
        app = Path(tmp) / f"blink-{hz}"
        subprocess.run([CLI, "init", app, "--board", "diretta"], check=True)
        shutil.copy(HERE / "main.rs", app / "src")
        project = app / "weird.toml"
        config = project.read_text() + f"""
[env.prototype.fabric.cores.led]
core = "blink"
pins = {{ out = "IO18" }}
params = {{ hz = {hz} }}
"""
        result = app / "target/weirdo/prototype"
        for mode, boot in [("ram", "ag32-usb-sram"), ("flash", "ag32-usb")]:
            project.write_text(config.replace("[env.prototype]", f'[env.prototype]\nboot = "{boot}"'))
            subprocess.run([CLI, "build"], cwd=app, check=True)
            executable = result / "riscv32imac-unknown-none-elf/release/app.bin"
            data = executable.read_bytes()
            # The greeting also contains the board name. Check the product string.
            assert b"Diretta\0" in data
            shutil.copy(executable, Path(tmp) / f"{hz}-{mode}.bin")
        circuit, = result.glob("fabric-*/fabric.bin")
        assert circuit.stat().st_size == 99944
        shutil.copy(circuit, Path(tmp) / f"{hz}-blink.bin")
    for name, runtime, binary in [
        ("embassy", "embassy", "app"),
        ("switch", "arduino", "arduino"),
        ("micropython", "micropython", "micropython"),
    ]:
        app = Path(tmp) / name
        subprocess.run([CLI, "init", app, "--board", "diretta", "--runtime", runtime], check=True)
        if name == "switch":
            shutil.copy(HERE / "switch.cpp", app / "src/main.cpp")
        subprocess.run([CLI, "build"], cwd=app, check=True)
        result = app / "target/weirdo/prototype"
        executable, = result.glob(f"riscv*/release/{binary}.bin")
        assert 0 < executable.stat().st_size <= 36 * 1024
        shutil.copy(executable, Path(tmp) / f"{name}.bin")
        if name == "micropython":
            # The second loader slot contains executable code for this port.
            second = executable.with_name("micropython-vm.bin")
            filename = second.name
        else:
            second, = result.glob("fabric-*/fabric.bin")
            filename = f"{name}-lights.bin"
        assert second.stat().st_size == 99944
        shutil.copy(second, Path(tmp) / filename)

    app = Path(tmp) / "chiare"
    subprocess.run([CLI, "init", app, "--board", "chiare", "--runtime", "arduino"], check=True)
    shutil.copy(HERE / "chiare.cpp", app / "src/main.cpp")
    subprocess.run([CLI, "build"], cwd=app, check=True)
    image = app / "target/weirdo/prototype/riscv32imc-unknown-none-elf/release/arduino.bin"
    assert b"Chiare" in image.read_bytes() and 0 < image.stat().st_size <= 60 * 1024
    shutil.copy(image, Path(tmp) / "chiare.bin")

    for file in sorted(Path(tmp).glob("*.bin")):
        manifest[file.name] = hashlib.sha256(file.read_bytes()).hexdigest()
        shutil.copy(file, OUTPUT)
    (OUTPUT / "sha256.json").write_text(json.dumps(manifest, indent=2) + "\n")
