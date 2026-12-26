#!/usr/bin/env python3
"""Build the static compiler pack on a development machine, never at user build time."""
import base64
import gzip
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile
import tomllib

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
RELEASE = "https://github.com/NoNamedCat/riscv-wasm-toolchain/releases/download/v0.1.0/riscv-wasm-toolchain.tar.gz"
SHA256 = "65c815904b29c7ac3fe942ecd1716748895f660b0087277857a21376e8acb5c7"
PIOC = ROOT / "board-definitions/logica-pioc.toml"
TOOLS = ("cc1plus", "riscv-as", "riscv-ld")


def one(items):
    item, = items
    return item


def capture(args):
    """Linker shim. Keep the same runtime, headers and scripts as the native lesson."""
    work = one(Path(a) for a in args if a.endswith("/sketch.a")).parent
    out = Path(os.environ["CAPTURE"])
    python = os.environ["PROFILE"] == "micropython"
    pioc = os.environ["PROFILE"] == "logica-pioc"
    board = "diretta" if python else "logica" if pioc else os.environ["PROFILE"]
    arch = {"logica": "ch32", "diretta": "ag32"}[board]
    tools = one((work / "tools/rust/lib/rustlib").glob("*/bin/rust-lld")).parent
    profile = tomllib.loads((HERE / f"{board}.toml").read_text())
    if python:
        profile["boot"] = "ag32-usb-packed"
        profile["memory"]["stack_size"] = 16384
    if pioc:
        profile["board"].update(tomllib.loads(PIOC.read_text()))
    if tomllib.loads((work / "resolved.toml").read_text()) != profile:
        raise ValueError("Weirdo configuration changed. Review the board profile before generating the SDK.")
    hardware = work / "arduino/user/hardware/weird" / arch
    for src, dest in [("cores/weird", "core"), ("libraries/Weird/src", "lib")]:
        for header in (hardware / src).rglob("*.h"):
            target = out / dest / header.relative_to(hardware / src)
            target.parent.mkdir(exist_ok=True, parents=True)
            shutil.copyfile(header, target)
    sdk = out / "sdk"
    sdk.mkdir()
    # LLD's repro contains exactly the inputs used, including generated scripts.
    archive = out.parent / "link.tar"
    # The IDE generates these from weird.toml for each build.
    generated = [f"--defsym={name}=0" for name in ("weird_board", "weird_board_start", "weird_circuit")]
    subprocess.run([tools / "rust-lld", "-flavor", "gnu", *args, *(generated if arch == "ag32" else []),
                    f"--reproduce={archive}"], check=True)
    with tarfile.open(archive) as tar:
        for entry in tar:
            name = Path(entry.name).name
            if name.endswith(".rcgu.o"):
                name = "runtime.o"
            elif name.startswith("libcompiler_builtins-") and name.endswith(".rlib"):
                name = "builtins.a"
            elif name == "sketch.a":
                name = "core.a"
            elif not name.endswith(".x"):
                continue
            with (sdk / name).open("xb") as f:
                f.write(tar.extractfile(entry).read())
    # There are two main.cpp files. Remove the user's functions, keep the core entry.
    ar = tools / "llvm-ar"
    objects = subprocess.check_output([ar, "t", sdk / "core.a"], text=True).splitlines()
    if python:
        # Retain the runtime's interned string pool. Make the placeholder
        # module tables private so --gc-sections drops them and the worker
        # can supply the upstream frozen-string tables for this exact VM.
        if objects.count("frozen_content.o") != 1:
            raise ValueError("Unexpected MicroPython archive layout")
        member = "frozen_content.o"
        subprocess.run([ar, "x", "core.a", member], cwd=sdk, check=True)
        tables = ["names", "str_sizes", "str_content", "mpy_content"]
        subprocess.run([tools / "llvm-objcopy",
                        *["--localize-symbol=mp_frozen_" + s for s in tables], member],
                       cwd=sdk, check=True)
        subprocess.run([ar, "r", "core.a", member], cwd=sdk, check=True)
        (sdk / member).unlink()
    elif objects[0] != "main.cpp.o" or objects.count("main.cpp.o") != 2:
        raise ValueError("Unexpected Arduino archive layout")
    else:
        subprocess.run([ar, "dN", "1", sdk / "core.a", "main.cpp.o"], check=True)
    symbols = subprocess.check_output([tools / "llvm-nm", "--defined-only", sdk / "core.a"], text=True)
    definitions = {line.split()[-1] for line in symbols.splitlines() if line.strip()}
    if python and not {"mp_qstr_frozen_const_pool", "mp_find_frozen_module",
                       "mp_lexer_new_from_str_len"}.issubset(definitions):
        raise ValueError("MicroPython runtime lacks frozen source support")
    if "weird_foreign_main" not in definitions or definitions.intersection({"loop", "setup"}):
        raise ValueError("SDK must contain the runtime entry point and no sketch")
    for obj in ("runtime.o", "core.a"):
        # The debugger finds the callers of library functions with .debug_frame.
        subprocess.run([tools / "llvm-objcopy", "--strip-debug", "--keep-section=.debug_frame",
                        "--keep-section=.rela.debug_frame", sdk / obj], check=True)
    # Sketches use its 64-bit and floating-point math, and the AG32 timer its
    # 64-bit divide. Retain the target objects from the native link, without
    # Cargo/LLVM metadata.
    builtins = sdk / "builtins.a"
    subprocess.run([ar, "d", builtins, "lib.rmeta"], check=True)
    subprocess.run([tools / "llvm-objcopy", "--strip-debug", "--remove-section=.llvmbc",
                    "--remove-section=.llvmcmd", builtins], check=True)
    if board == "diretta":
        return
    # GNU ld processes INSERT scripts before the main script. Declare memory first.
    script = sdk / "link.x"
    if not script.read_text().startswith("INCLUDE memory.x\n"):
        raise ValueError("Review the QingKe linker script before building the SDK")
    script.write_text(script.read_text().removeprefix("INCLUDE memory.x\n"))
    if pioc:
        # The rest is the same as without the PIOC.
        for f in out.rglob("*"):
            if f.is_file() and f.relative_to(out).as_posix() not in (
                    "core/weird_board.h", "sdk/memory.x", "sdk/runtime.o"):
                f.unlink()


def board_pack(temp, stage, board):
    inputs = temp / (board + "-inputs")
    inputs.mkdir()
    project = temp / board
    cli = Path(os.environ.get("WEIRDO", ROOT / "target/debug/weirdo")).resolve()
    if board == "micropython":
        subprocess.run([cli, "init", project, "--board", "diretta", "--runtime", board], check=True)
        for path in ("weird.toml", "boards/diretta.toml"):
            expected = HERE / (board if path == "weird.toml" else "diretta") / path
            if (project / path).read_bytes() != expected.read_bytes():
                raise ValueError(f"Refresh the browser MicroPython snapshot of {path}")
        (project / "src/main.py").write_text("pass\n")
    elif board.startswith("logica"):
        subprocess.run([cli, "init", project, "--board", "logica", "--runtime", "arduino"], check=True)
        for path in ["weird.toml", "boards/logica.toml"]:
            if (project / path).read_bytes() != (HERE / "logica" / path).read_bytes():
                raise ValueError(f"Refresh the browser snapshot of {path} from weirdo init")
        shutil.copyfile(HERE.parent / "tutorial/logica.cpp", project / "src/main.cpp")
        if board == "logica-pioc":
            with (project / "boards/logica.toml").open("a") as definition:
                definition.write(PIOC.read_text())
            shutil.copyfile(HERE / "pioc.cpp", project / "src/main.cpp")
    else:
        shutil.copytree(HERE / board, project)
    env = dict(os.environ, WEIRDO_SDK=str(ROOT), CAPTURE=str(inputs), PROFILE=board,
               CARGO_ENCODED_RUSTFLAGS="\x1f".join([f"-Clinker={temp / 'ld.lld'}", "--cfg=browser_board"]))
    subprocess.run([cli, "build"], cwd=project, env=env, check=True)
    if not board.startswith("logica"):
        # Keep the exact circuit validated by the CLI with this SDK's runtime.
        fabric = one(project.glob("target/weirdo/prototype/fabric-*/fabric.bin"))
        shutil.copyfile(fabric, inputs / "fabric.bin")
    pack_files(stage / f"{board}.json", inputs)


def pack_files(path, inputs):
    files = {str(f.relative_to(inputs)): base64.b64encode(f.read_bytes()).decode()
             for f in sorted(inputs.rglob("*")) if f.is_file()}
    path.write_text(json.dumps(files, separators=(",", ":")))


def remapped():
    # Keep source locations useful in panics without disclosing the build account.
    env = os.environ.copy()
    flags = (env["CARGO_ENCODED_RUSTFLAGS"].split("\x1f") if "CARGO_ENCODED_RUSTFLAGS" in env
             else env.get("RUSTFLAGS", "").split())
    cargo = Path(env.get("CARGO_HOME", Path.home() / ".cargo")).resolve()
    flags.extend([f"--remap-path-prefix={ROOT}=/src", f"--remap-path-prefix={cargo}=/cargo"])
    env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(filter(None, flags))
    return env


def build_checker(stage):
    env = remapped()
    target = HERE / "target"
    env["CARGO_TARGET_DIR"] = str(target)
    subprocess.run(["cargo", "build", "--locked", "--release", "--target", "wasm32-unknown-unknown"],
                   cwd=HERE, env=env, check=True)
    shutil.copyfile(target / "wasm32-unknown-unknown/release/weirdo_browser_check.wasm",
                    stage / "check.wasm")


def build_fabric(stage):
    """The circuit engine for a browser, and the device data it reads."""
    env = dict(remapped(), CARGO_PROFILE_RELEASE_DEBUG="0", CARGO_PROFILE_RELEASE_STRIP="true")
    output = subprocess.check_output(
        ["cargo", "build", "--locked", "--release", "--target", "wasm32-wasip1", "-p", "weird-agrv2k",
         "--bin", "ag32-fabric", "--message-format=json-render-diagnostics"], cwd=ROOT, env=env, text=True)
    artifact = one(name for line in output.splitlines()
                   for name in json.loads(line).get("filenames", []) if name.endswith("ag32-fabric.wasm"))
    data = ROOT / "crates/weird-agrv2k/data"
    files = [f for f in sorted(data.rglob("*")) if f.is_file()]
    contents = [f.read_bytes() for f in files]
    # app/src/fabric/engine.ts reads this. Lines of "path size", a blank line, the files.
    index = "".join(f"{f.relative_to(data).as_posix()} {len(b)}\n" for f, b in zip(files, contents))
    for name, blob in [("engine", Path(artifact).read_bytes()),
                       ("data", (index + "\n").encode() + b"".join(contents))]:
        (stage / f"fabric-{name}.pack").write_bytes(gzip.compress(blob, 9, mtime=0))


def generate(temp):
    from rust import pack as rust_pack
    stage = temp / "pack"
    stage.mkdir()
    # Keep intermediate Rust builds off the distribution volume when TMPDIR
    # points at a larger scratch disk. Only the final pack needs atomic rename.
    with tempfile.TemporaryDirectory() as scratch:
        rust_pack.generate(Path(scratch), stage, pack_files)
    inputs = temp / "sysroot"
    (temp / "ld.lld").symlink_to(HERE / "prepare.py")
    for board in ("logica", "logica-pioc", "diretta", "micropython"):
        board_pack(temp, stage, board)
    build_checker(stage)
    build_fabric(stage)
    archive = HERE / "target/gcc.tar.gz"
    if not archive.exists():
        subprocess.run(["curl", "-fL", "--retry", "2", RELEASE, "-o", temp / "gcc.tar.gz"], check=True)
        shutil.move(temp / "gcc.tar.gz", archive)
    if hashlib.sha256(archive.read_bytes()).hexdigest() != SHA256:
        raise ValueError(f"Compiler checksum failed. Remove {archive} and retry.")
    with tarfile.open(archive) as tar:
        for tool in TOOLS:
            for ext in (".js", ".wasm"):
                name = tool + ext
                data = tar.extractfile("./" + name).read()
                if ext == ".js":
                    data = data.split(b"\n", 1)[1] + b"\nexport default createModule;\n"
                (stage / name).write_bytes(data)
        for entry in tar:
            path = Path(entry.name)
            if path.parts[:2] == ("sysroot", "include") and entry.isfile() and ".." not in path.parts:
                dest = inputs / path.relative_to("sysroot")
                dest.parent.mkdir(exist_ok=True, parents=True)
                dest.write_bytes(tar.extractfile(entry).read())
    pack_files(stage / "headers.json", inputs)
    manifest = {f.name: hashlib.sha256(f.read_bytes()).hexdigest() for f in sorted(stage.iterdir())}
    (stage / "manifest.json").write_text(json.dumps(manifest, indent=2))
    previous = HERE / "pack"
    if previous.exists():
        previous.rename(temp / "previous")
    stage.rename(previous)


if __name__ == "__main__":
    if Path(sys.argv[0]).name == "ld.lld":
        capture(sys.argv[1:])
    else:
        with tempfile.TemporaryDirectory(dir=HERE) as directory:
            generate(Path(directory))
