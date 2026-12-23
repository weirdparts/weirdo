"""Package a native build. macOS archives are finalized only by the signing job."""
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import tomllib

target, = sys.argv[1:]
root = Path(__file__).resolve().parents[2]
tauri = root / "app/src-tauri"
bundle = tauri / "target/release/bundle"
version = json.loads((tauri / "tauri.conf.json").read_text())["version"]
windows = "windows" in target
exe = "weirdo.exe" if windows else "weirdo"
cli = tauri / "binaries" / ("weirdo-" + target + (".exe" if windows else ""))
out = root / "app/downloads"
out.mkdir()
if (subprocess.check_output([cli, "--version"], text=True).strip() != f"weirdo {version}"
        or tomllib.loads((tauri / "Cargo.toml").read_text())["package"]["version"] != version):
    raise SystemExit("CLI and desktop versions must match")
with tempfile.TemporaryDirectory() as temp:
    subprocess.run([cli, "init", "blink", "--board", "chiare", "--runtime", "rust"],
                   cwd=temp, check=True)
    if "apple" in target:
        app = bundle / "macos/Weirdware.app"
        if (app / "Contents/MacOS/weirdo").read_bytes() != cli.read_bytes():
            raise SystemExit("Unexpected CLI in app bundle")
        subprocess.run(["ditto", "-c", "-k", "--keepParent", app, out / "Weirdware.zip"], check=True)
    else:
        stem = f"weirdo-{version}-{target}"
        stage = Path(temp) / stem
        stage.mkdir()
        for item in [root / "LICENSE-MIT", root / "LICENSE-APACHE"]:
            shutil.copy2(item, stage)
        shutil.copy2(cli, stage / exe)
        shutil.make_archive(str(out / stem), "zip" if windows else "xztar", temp, stem)
        suffix = ".exe" if windows else ".deb"
        installer, = (bundle / ("nsis" if windows else "deb")).glob("*" + suffix)
        shutil.copy2(installer, out / f"Weirdware-{version}-{target}{suffix}")
