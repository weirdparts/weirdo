"""Package the WASI compiler, target sysroots, application bindings and native board runtimes."""
import gzip
import hashlib
import io
import os
from pathlib import Path
import shutil
import subprocess
import tarfile
import tomllib

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
RELEASE = "https://github.com/oligamiq/rust_wasm/releases/download/v0.2.1-release/"
BUILTINS = "https://static.crates.io/crates/compiler_builtins/compiler_builtins-0.1.125.crate"


def download(url, digest):
    cache = HERE.parent / "target" / url.split("/")[-1]
    cache.parent.mkdir(exist_ok=True, parents=True)
    if not cache.exists():
        subprocess.run(["curl", "-fsSL", "--retry", "2", url, "-o", cache], check=True)
    data = cache.read_bytes()
    if hashlib.sha256(data).hexdigest() != digest:
        raise ValueError(f"Unexpected checksum for {url}. Remove {cache} and retry.")
    return data


def compress(path, data):
    path.write_bytes(gzip.compress(data, compresslevel=6, mtime=0))


def compiler(stage, work):
    br = download(RELEASE + "rustc_opt.wasm.br", "10f06919521c61f177b432ae7fd08cc3d4547efc3b13c2f547560fb53cf05ca6")
    code = subprocess.check_output(["node", "-e", "process.stdout.write(require('node:zlib').brotliDecompressSync(require('node:fs').readFileSync(0)))"], input=br)
    (work / "rustc.wasm").write_bytes(code)
    compress(stage / "rustc.pack", code)
    for archive in [
        download(RELEASE + "rust-src.tar.gz", "ae85344351370572e0a16572e0e2cddd09d18500b032192d4e843dd5422af47b"),
        download(BUILTINS, "bd02a01d7bc069bed818e956600fe437ee222dd1d6ad92bfb9db87b43b71fd87"),
    ]:
        with tarfile.open(fileobj=io.BytesIO(archive)) as tar:
            tar.extractall(work, filter="data")
    for name in ("api.rs", "tasks.rs"):
        shutil.copyfile(HERE / name, work / name)
    shutil.copytree(ROOT / "crates/weird-hal-agm/src", work / "hal")
    for arch in ("imc", "imac"):
        triple = f"riscv32{arch}-unknown-none-elf"
        lib = Path("lib/rustlib") / triple / "lib"
        (work / lib).mkdir(parents=True)
        flags = ["node", "--no-warnings", HERE / "compile.cjs", "--target", triple,
                 "--crate-type", "rlib", "-Copt-level=s", "-Cpanic=abort",
                 "-Ccodegen-units=1", "-Zno-parallel-backend"]
        for crate, src, args in [
            ("core", "core/src/lib.rs", []),
            ("compiler_builtins", "compiler_builtins-0.1.125/src/lib.rs",
             ["--cfg", 'feature="compiler-builtins"', "--cfg", 'feature="mem"']),
        ]:
            subprocess.run([*flags, "--crate-name", crate, src, "--edition", "2021",
                            "--out-dir", lib, *args], cwd=work, check=True)
            compress(stage / f"{arch}-{crate}.pack", (work / lib / f"lib{crate}.rlib").read_bytes())
        for board in ("chiare", "diretta"):
            for mode in ("rust", "embassy"):
                if (arch == "imac") != (board == "diretta" and mode == "rust"):
                    continue
                subprocess.run([*flags, "--crate-name", "weird_hal", "--edition", "2024",
                                "-Zunstable-options", "--cfg", board, "--cfg", mode, "--cfg", "browser",
                                *(["--cfg", 'feature="embassy-time-driver"'] if mode == "embassy" else []),
                                "api.rs", "-o", f"lib{board}-{mode}.rlib"], cwd=work, check=True)


def board_pack(temp, stage, work, board, mode, pack_files, *, flash=False):
    bindings = board + "-" + mode
    profile = bindings + ("-flash" if flash else "")
    project = temp / profile
    cli = Path(os.environ.get("WEIRDO", ROOT / "target/debug/weirdo")).resolve()
    subprocess.run([cli, "init", project, "--board", board, "--runtime", mode], check=True)
    if flash:
        config = project / "weird.toml"
        source = config.read_text()
        if source.count("[env.prototype]") != 1:
            raise ValueError("Review the Diretta Rust starter")
        config.write_text(source.replace("[env.prototype]", '[env.prototype]\nboot = "ag32-usb"'))
    shutil.copyfile(HERE / "runtime.rs", project / "src/main.rs")
    # The placeholder is used only for LLD's packaging link. The captured
    # object still has an undefined browser_main provided by edited main.rs.
    shim = work / "ld.lld"
    shim.write_text('#!/bin/sh\nexec "$LLD" -flavor gnu "$@" --defsym=browser_main=0 --reproduce="$CAPTURE"\n')
    shim.chmod(0o755)
    sysroot = Path(subprocess.check_output(["rustc", "--print", "sysroot"], text=True).strip())
    lld, = (sysroot / "lib/rustlib").glob("*/bin/rust-lld")
    flags = [f"-Clinker={shim}", "--check-cfg=cfg(browser_async)",
             '--check-cfg=cfg(feature,values("ag32vf303kcu6","ch32x035g8u6"))']
    if mode == "embassy":
        flags.append("--cfg=browser_async")
    archive = work / "link.tar"
    archive.unlink(missing_ok=True)
    env = dict(os.environ, LLD=str(lld), CAPTURE=str(archive), CARGO_ENCODED_RUSTFLAGS="\x1f".join(flags))
    env.pop("CARGO_TARGET_DIR", None)
    # The scratch workspace may be outside the repo's rust-toolchain.toml.
    env["RUSTUP_TOOLCHAIN"] = subprocess.check_output(["rustup", "show", "active-toolchain"], cwd=ROOT, text=True).split()[0]
    subprocess.run([cli, "build"], cwd=project, env=env, check=True)
    out = temp / (profile + "-inputs")
    sdk = out / "sdk"
    sdk.mkdir(parents=True)
    shutil.copyfile(work / f"lib{bindings}.rlib", sdk / "libweird_hal.rlib")
    with tarfile.open(archive) as tar:
        for entry in tar:
            name = Path(entry.name).name
            if name.endswith(".rcgu.o"):
                name = "runtime.o"
            elif not name.endswith(".x"):
                continue
            with (sdk / name).open("xb") as dest:
                dest.write(tar.extractfile(entry).read())
    # This tool runs outside Cargo, which normally supplies Rust's LLVM library path.
    tools_env = os.environ.copy()
    libdirs = [str(sysroot / "lib"), tools_env.get("LD_LIBRARY_PATH")]
    tools_env["LD_LIBRARY_PATH"] = os.pathsep.join(filter(None, libdirs))
    subprocess.run([lld.parent / "rust-objcopy", "--strip-debug", sdk / "runtime.o"],
                   env=tools_env, check=True)
    build = project / "target/weirdo/prototype"
    resolved, = build.glob("resolved-*.toml")
    expected = tomllib.loads((HERE.parent / f"{board}.toml").read_text())
    if mode == "embassy":
        expected["executor"] = "embassy"
    elif board == "diretta":
        expected["boot"] = "ag32-usb" if flash else "ag32-usb-sram"
        del expected["fabric"]["cores"]["lights"]
    if tomllib.loads(resolved.read_text()) != expected:
        raise ValueError(f"Review the {profile} SDK profile before packaging")
    if board == "diretta":
        fabric, = build.glob("fabric-*/fabric.bin")
        shutil.copyfile(fabric, out / "fabric.bin")
    else:
        script = sdk / "link.x"
        script.write_text(script.read_text().removeprefix("INCLUDE memory.x\n"))
    pack_files(stage / f"{profile}.json", out)
    shutil.rmtree(project)


def generate(temp, stage, pack_files):
    work = temp / "rust"
    work.mkdir()
    compiler(stage, work)
    for board in ("chiare", "diretta"):
        for mode in ("rust", "embassy"):
            board_pack(temp, stage, work, board, mode, pack_files)
    board_pack(temp, stage, work, "diretta", "rust", pack_files, flash=True)
