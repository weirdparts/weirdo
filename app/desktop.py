"""Build a native sidecar, create an offline tool pack, or test it in a fresh store."""
import argparse
import gzip
import io
import sys
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tarfile
import tempfile
import tomllib
import urllib.request

APP = Path(__file__).resolve().parent
TOOLS = APP.parent / "crates/weirdo/src/toolchain"
STARTERS = ("chiare-arduino", "diretta-rust", "diretta-micropython", "chiare-rust",
            "diretta-arduino", "chiare-embassy", "diretta-embassy")
ARDUINO = {
    "aarch64-apple-darwin": "arm64-apple-darwin",
    "x86_64-apple-darwin": "x86_64-apple-darwin",
    "aarch64-unknown-linux-gnu": "arm64-linux-gnueabihf",
    "x86_64-unknown-linux-gnu": "x86_64-pc-linux-gnu",
}


def sha(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def packages(host):
    if "windows" in host:
        data = tomllib.loads((TOOLS / "windows/rust-1.95.0.toml").read_text())
        data.update(tomllib.loads((TOOLS / "windows/build.toml").read_text()))
        sources = tomllib.loads((TOOLS / "2026.12.10-r2.toml").read_text())["sources"]
        for name in ("target", "ch32-target", "newlib", "micropython", "arduino-api"):
            data[name] = sources[name]
        for item in data.values():
            yield item["sha256"], item["url"]
    else:
        for manifest in sorted(TOOLS.glob("*.toml")):
            data = tomllib.loads(manifest.read_text())
            for item in [*data["sources"].values(), *data["hosts"][host].values()]:
                yield item["sha256"], item["url"]
    index = json.loads((TOOLS / "arduino-index.json").read_text())
    for tool in index["packages"][0]["tools"]:
        if "windows" in host:
            platform = "i686-mingw32" if tool["name"] == "ctags" else "x86_64-mingw32"
        elif tool["name"] != "ctags":
            platform = ARDUINO[host]
        else:
            continue
        item = next(s for s in tool["systems"] if s["host"] == platform)
        yield item["checksum"].removeprefix("SHA-256:"), item["url"]


def pack(host, store, dest):
    # This must be a dedicated build store. Never archive a user's Cargo home.
    cargo = store / "cargo-home"
    if host not in ARDUINO and host not in ("x86_64-pc-windows-msvc", "x86_64-pc-windows-gnu"):
        raise SystemExit(f"No qualified offline tool manifest for {host}")
    dest.mkdir(parents=True, exist_ok=True)
    downloads = dest / "downloads"
    downloads.mkdir(exist_ok=True)
    inventory = dict(packages(host))
    for digest, url in inventory.items():
        source = store / "downloads" / digest
        target = downloads / digest
        if target.is_file() and sha(target) == digest:
            continue
        with tempfile.NamedTemporaryFile(dir=downloads, delete=False) as f:
            if source.exists():
                with source.open("rb") as stream:
                    shutil.copyfileobj(stream, f)
            else:
                print("Fetching", url, flush=True)
                with urllib.request.urlopen(url, timeout=120) as stream:
                    shutil.copyfileobj(stream, f)
        tmp = Path(f.name)
        if sha(tmp) != digest:
            tmp.unlink()
            raise SystemExit(f"Checksum mismatch for {url}")
        tmp.replace(target)
    if set(p.name for p in downloads.iterdir()) != inventory.keys():
        raise SystemExit("Unexpected files in downloads. Use an empty output folder.")
    patterns = ("registry/cache/index.crates.io-*/*.crate",
                "registry/index/index.crates.io-*/config.json",
                "registry/index/index.crates.io-*/.cache/**/*",
                "git/db/ch32-hal-*/HEAD", "git/db/ch32-hal-*/config",
                "git/db/ch32-hal-*/objects/pack/*.pack",
                "git/db/ch32-hal-*/objects/pack/*.idx", "git/db/ch32-hal-*/refs/commit/*")
    with (dest / "cargo.tar.gz").open("wb") as raw, gzip.GzipFile(
            filename="", fileobj=raw, mode="wb", mtime=0) as gz, tarfile.open(
            mode="w|", fileobj=gz) as tar:
        for pattern in patterns:
            paths = sorted(p for p in cargo.glob(pattern) if p.is_file())
            if not paths:
                raise SystemExit(f"Missing {pattern}. Populate a clean starter store first.")
            for path in paths:
                if path.is_symlink() or not path.resolve().is_relative_to(cargo.resolve()):
                    raise SystemExit("Unexpected link in Cargo store")
                info = tarfile.TarInfo(path.relative_to(cargo).as_posix())
                info.size = path.stat().st_size
                with path.open("rb") as f:
                    if path.name == "config":
                        # Recreate the bare repository without local Git configuration.
                        data = b"[core]\n\tbare = true\n\trepositoryformatversion = 0\n"
                        info.size = len(data)
                        tar.addfile(info, io.BytesIO(data))
                    else:
                        tar.addfile(info, f)
    digest = sha(dest / "cargo.tar.gz")
    (dest / "cargo.sha256").write_text(digest + "\n")
    (dest / "inventory.json").write_text(json.dumps(
        dict(host=host, cargo=digest, tools=inventory), indent=2, sort_keys=True) + "\n")


def check_diretta_circuit(cli, parent, env):
    """Synthesize the documented Verilog example, then exercise the offline cache."""
    guide = (APP.parent / "docs/src/content/docs/hal/verilog.md").read_text(encoding="utf-8")
    def snippet(language):
        return guide.split("```" + language + "\n", 1)[1].split("```", 1)[0]
    with tempfile.TemporaryDirectory(dir=parent, prefix="Verilog ") as work:
        project = Path(work) / "counter"
        subprocess.run([cli, "init", "counter", "--board", "diretta", "--runtime", "rust"],
                       env=env, cwd=work, check=True)
        (project / "fabric").mkdir(exist_ok=True)
        (project / "fabric/edges.v").write_text(snippet("verilog"), encoding="utf-8")
        with (project / "weird.toml").open("a", encoding="utf-8") as manifest:
            manifest.write("\n" + snippet("toml"))
        subprocess.run([cli, "sync", "--offline"], cwd=project, env=env, check=True)
        subprocess.run([cli, "build"], cwd=project, env={**env, "CARGO_NET_OFFLINE": "true"}, check=True)
        image, = project.glob("target/weirdo/prototype/fabric-*/fabric.bin")
        if image.stat().st_size != 99944:
            raise SystemExit("Unexpected size for the custom Diretta circuit")
        print("Diretta Verilog passed", flush=True)

        # The Rust starter defaults to RAM. Check the same circuit with the
        # persistent USB image layout too, without touching a device.
        manifest = project / "weird.toml"
        contents = manifest.read_text(encoding="utf-8")
        manifest.write_text(contents.replace("[env.prototype]\n",
                            '[env.prototype]\nboot = "ag32-usb"\n', 1), encoding="utf-8")
        assert tomllib.loads(manifest.read_text(encoding="utf-8"))["env"]["prototype"]["boot"] == "ag32-usb"
        offline = {**env, "CARGO_NET_OFFLINE": "true"}
        subprocess.run([cli, "sync", "--offline"], cwd=project, env=offline, check=True)
        subprocess.run([cli, "build"], cwd=project, env=offline, check=True)
        print("Diretta Rust flash image passed", flush=True)


def starters(cli, store, bundle):
    env = {k: v for k, v in os.environ.items() if not k.startswith(
        ("WEIRDO_", "CARGO_", "RUSTFLAGS", "RUSTC", "RUSTDOC"))}
    env["WEIRDO_HOME"] = str(store)
    if bundle:
        env.update(WEIRDO_BUNDLE=str(bundle), CARGO_NET_OFFLINE="true")
    failures = []
    for project in STARTERS:
        board, runtime = project.split("-")
        folder = store.parent / "projects" / project
        folder.parent.mkdir(parents=True, exist_ok=True)
        def run(*args):
            subprocess.run([cli, *args], cwd=folder, env=env, check=True)
        try:
            if not folder.exists():
                subprocess.run([cli, "init", project, "--board", board, "--runtime", runtime],
                               cwd=folder.parent, env=env, check=True)
            run("sync", *(["--offline"] if bundle else []))
            run("build")
            run("sync", "--locked", "--offline")
            print(project, "passed", flush=True)
        except subprocess.CalledProcessError:
            failures.append(project)
            print(project, "failed", flush=True)
    if "diretta-rust" not in failures:
        check_diretta_circuit(cli, store.parent, env)
    if failures:
        raise SystemExit("Failed starter builds: " + ", ".join(failures))


def sidecars(cli, flags=()):
    cli.parent.mkdir(exist_ok=True)
    output = subprocess.check_output(["cargo", "build", "--locked", "--release",
        *flags, "-p", "weirdo", "--bin", "weirdo", "--message-format=json-render-diagnostics"],
        cwd=APP.parent, text=True)
    binary = next(m["executable"] for m in map(json.loads, output.splitlines())
                  if m.get("executable") and m["target"]["name"] == "weirdo")
    shutil.copy2(binary, cli)
    # rustc invoked directly does not inherit Cargo's path remapping.
    subprocess.run(["rustc", "--edition=2024", "-O", "-C", "strip=symbols", *flags,
                    "src-tauri/stdio.rs", "-o", cli.with_name(
                        cli.name.replace("weirdo-", "weirdo-mcp-"))], cwd=APP, check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=["sidecar", "pack", "check", "smoke", "starters"])
    parser.add_argument("--target", choices=["aarch64-apple-darwin", "x86_64-apple-darwin"],
                        help="Also build macOS sidecars for a second architecture")
    parser.add_argument("--output", type=Path, default=APP / "src-tauri/offline")
    parser.add_argument("--prepared-store", type=Path,
                        help="Dedicated seven-starter store created in a clean build environment")
    args = parser.parse_args()
    host = next(line.split()[1] for line in subprocess.check_output(
        ["rustc", "-vV"], text=True).splitlines() if line.startswith("host:"))
    cli = APP / "src-tauri/binaries" / ("weirdo-" + host + (".exe" if os.name == "nt" else ""))
    if args.action == "smoke":
        metadata = json.loads(subprocess.check_output(
            ["cargo", "metadata", "--no-deps", "--format-version=1"], cwd=APP / "src-tauri"))
        exe = Path(metadata["target_directory"]) / "debug" / ("weirdo-desktop" + cli.suffix)
        command = [str(exe)]
        if sys.platform.startswith("linux") and not os.environ.get("DISPLAY"):
            command = ["xvfb-run", "-a", *command]
        env = dict(os.environ)
        env.setdefault("WEIRDWARE_SMOKE", "chiare")
        subprocess.run(command, check=True, env=env, timeout=1200)
        return
    if args.action == "sidecar":
        sidecars(cli)
        if args.target and args.target != host:
            if sys.platform != "darwin":
                parser.error("Cross-compiling the Mac app requires macOS")
            sidecars(cli.with_name("weirdo-" + args.target), ["--target", args.target])
        subprocess.run(["node", "build-starters.mjs"], cwd=APP, check=True,
                       env=dict(os.environ, WEIRDO=str(cli)))
        return
    with tempfile.TemporaryDirectory(prefix="weirdware-") as work:
        store = Path(work).resolve() / "store"
        if args.action == "starters":
            starters(cli, store, None)
        elif args.action == "check":
            starters(cli, store, args.output.resolve())
        else:
            if args.prepared_store:
                store = args.prepared_store.resolve()
            else:
                starters(cli, store, None)
            pack(host, store, args.output.resolve())


if __name__ == "__main__":
    main()
