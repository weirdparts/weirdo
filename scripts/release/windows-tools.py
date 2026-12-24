"""Pack the Windows FPGA host and the target-only MicroPython VM.

Use a stripped, path-remapped ag32-fabric.exe built without the yosys feature.
Run web/compiler/prepare.py first to generate the matching Diretta archive.
No Windows runtime calls a browser, interpreter or POSIX shell to build firmware.
"""
import argparse
import base64
import hashlib
import io
import json
from pathlib import Path
import subprocess
import tarfile

ROOT = Path(__file__).resolve().parents[2]


def package(engine, vm, output):
    data = Path("crates/weird-agrv2k/data")
    files = subprocess.check_output(["git", "ls-files", "-z", str(data)], cwd=ROOT)
    members = {"bin/ag32-fabric.exe": engine.read_bytes(),
               "vm.a": base64.b64decode(json.loads(vm.read_bytes())["sdk/core.a"], validate=True)}
    if not members["bin/ag32-fabric.exe"].startswith(b"MZ") or not members["vm.a"].startswith(b"!<arch>\n"):
        raise ValueError("Expected a Windows executable and RISC-V archive")
    for name in ("LICENSE-APACHE", "LICENSE-MIT", "app/notices/runtimes.txt", "app/notices/sources.txt"):
        members[Path(name).name] = (ROOT / name).read_bytes()
    for name in files.decode().rstrip("\0").split("\0"):
        path = ROOT / name
        if path.is_symlink():
            raise ValueError(name)
        members[path.relative_to(ROOT / data.parent).as_posix()] = path.read_bytes()
    with tarfile.open(output, "w:xz", preset=3) as archive:
        for name, payload in sorted(members.items()):
            if any(p in payload for p in (b"/Users/", b"/Volumes/", b"C:\\Users\\", str(ROOT).encode())):
                raise ValueError("Local path in " + name)
            entry = tarfile.TarInfo("weirdo-windows/" + name)
            entry.size = len(payload)
            entry.mode = 0o755 if name.endswith(".exe") else 0o644
            archive.addfile(entry, io.BytesIO(payload))
    with output.open("rb") as f:
        print(hashlib.file_digest(f, "sha256").hexdigest(), output.name, sep="  ")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("engine", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--vm", type=Path, default=ROOT / "web/compiler/pack/micropython.json")
    args = parser.parse_args()
    package(args.engine, args.vm, args.output)
