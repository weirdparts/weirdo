"""Package a release build. macOS archives are finalized only by the signing job."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import tomllib

target, = sys.argv[1:]
root = Path(__file__).resolve().parents[2]
tauri = root / "app/src-tauri"
host = next(line.split()[1] for line in subprocess.check_output(
    ["rustc", "-vV"], text=True).splitlines() if line.startswith("host:"))
cross = target != host
if cross and {host, target} != {"x86_64-apple-darwin", "aarch64-apple-darwin"}:
    raise SystemExit("Only macOS builds support cross-compilation")
bundle = tauri / "target" / (target if cross else "") / "release/bundle"
version = json.loads((tauri / "tauri.conf.json").read_text())["version"]
windows = "windows" in target
exe = "weirdo.exe" if windows else "weirdo"
cli = tauri / "binaries" / ("weirdo-" + target + (".exe" if windows else ""))
# Only the host executable can run on an Intel builder. The release
# checklist runs the packaged ARM executables on Apple silicon.
native = cli.with_name("weirdo-" + host) if cross else cli
out = root / "app/downloads"
out.mkdir()
if (subprocess.check_output([native, "--version"], text=True).strip() != f"weirdo {version}"
        or tomllib.loads((tauri / "Cargo.toml").read_text())["package"]["version"] != version):
    raise SystemExit("CLI and desktop versions must match")
with tempfile.TemporaryDirectory() as temp:
    if "apple" in target:
        app = bundle / "macos/Weirdware.app"
        binaries = app / "Contents/MacOS"
        subprocess.run(["ditto", "-c", "-k", "--keepParent", app, out / "Weirdware.zip"], check=True)
    else:
        stem = f"weirdo-{version}-{target}"
        stage = Path(temp) / stem
        stage.mkdir()
        for item in [root / "LICENSE-MIT", root / "LICENSE-APACHE"]:
            shutil.copy2(item, stage)
        shutil.copy2(cli, stage / exe)
        shutil.make_archive(str(out / stem), "zip" if windows else "xztar", temp, stem,
                            owner="root", group="root")
        suffix = ".exe" if windows else ".deb"
        installer, = (bundle / ("nsis" if windows else "deb")).glob("*" + suffix)
        shutil.copy2(installer, out / f"Weirdware-{version}-{target}{suffix}")

        # Check the installer payload as a user would receive it. The IDE
        # looks up both helpers next to its own executable.
        unpacked = Path(temp) / "installed"
        if windows:
            subprocess.run(["7z", "x", "-bd", "-bso0", f"-o{unpacked}", installer], check=True)
            binaries = unpacked
        else:
            subprocess.run(["dpkg-deb", "--extract", installer, unpacked], check=True)
            binaries = unpacked / "usr/bin"
    for name in ("weirdo", "weirdware-mcp", "weirdware-desktop"):
        if not os.access(binaries / (name + (".exe" if windows else "")), os.X_OK):
            raise SystemExit(f"Missing executable in desktop installer: {name}")
        if "apple" in target:
            arch = "arm64" if target.startswith("aarch64") else "x86_64"
            subprocess.run(["lipo", binaries / name, "-verify_arch", arch], check=True)
    installed = binaries / exe
    if installed.read_bytes() != cli.read_bytes():
        raise SystemExit("Unexpected CLI in desktop installer")
    subprocess.run([native if cross else installed, "init", "blink", "--board", "chiare", "--runtime", "rust"],
                   cwd=temp, check=True)
