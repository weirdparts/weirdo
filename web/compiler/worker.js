import { loadRust, compileRust } from "../../app/src/rust.js";
// Module worker. Only the tool installation step performs network I/O.
// Each command gets a new in-memory filesystem and a fresh Wasm instance.
const decode = new TextDecoder();
async function digest(bytes) {
  const hash = await crypto.subtle.digest("SHA-256", bytes);
  return Array.from(new Uint8Array(hash), (b) =>
    b.toString(16).padStart(2, "0"),
  ).join("");
}

async function load(root, target, python, runtime, flash) {
  if (target !== "diretta" && target !== "logica")
    throw Error("Unknown compiler target");
  const diretta = target === "diretta";
  const rust = runtime === "rust" || runtime === "embassy";
  const profile = rust
    ? target + "-" + runtime + (flash ? "-flash" : "")
    : python
      ? "micropython"
      : target;

  if (python && !diretta) throw Error("MicroPython needs Diretta");
  const response = await fetch(new URL("manifest.json", root));
  if (!response.ok)
    throw Error("Compiler pack missing. Run web/compiler/prepare.py.");
  const manifest = await response.json();
  async function read(file) {
    const response = await fetch(new URL(file, root));
    if (!response.ok) throw Error("Missing " + file);
    const bytes = await response.arrayBuffer();
    if ((await digest(bytes)) !== manifest[file])
      throw Error("Checksum failed for " + file);
    return bytes;
  }
  async function tool(name) {
    const [js, code] = await Promise.all([
      read(name + ".js"),
      read(name + ".wasm").then(WebAssembly.compile),
    ]);
    const url = URL.createObjectURL(
      new Blob([js], { type: "text/javascript" }),
    );
    try {
      const { default: create } = await import(/* @vite-ignore */ url);
      return async (args, files, output, log) => {
        const mod = await create({
          noInitialRun: true,
          print: log,
          printErr: log,
          instantiateWasm(imports, receive) {
            const instance = new WebAssembly.Instance(code, imports);
            receive(instance);
            return instance.exports;
          },
        });
        for (const [path, bytes] of Object.entries(files)) {
          if (path.includes("/"))
            mod.FS.mkdirTree(path.slice(0, path.lastIndexOf("/")));
          mod.FS.writeFile(path, bytes);
        }
        const status = mod.callMain(args);
        if (status) throw Error(name + " failed (" + status + ")");
        return mod.FS.readFile(output);
      };
    } finally {
      URL.revokeObjectURL(url);
    }
  }

  const [compile, assemble, link, check, common, sdk, rustTools] =
    await Promise.all([
      python || rust ? undefined : tool("cc1plus"),
      rust ? undefined : tool("riscv-as"),
      tool("riscv-ld"),
      read("check.wasm").then(WebAssembly.compile),
      python || rust ? undefined : read("headers.json"),
      read(profile + ".json"),
      rust
        ? loadRust(
            read,
            diretta && runtime === "rust",
            runtime === "embassy",
            flash,
          )
        : undefined,
    ]);
  const headers = {},
    objects = {};
  const input = {
    ...(common ? JSON.parse(decode.decode(common)) : {}),
    ...JSON.parse(decode.decode(sdk)),
  };
  let fabric;
  if (diretta) {
    fabric = Uint8Array.from(atob(input["fabric.bin"]), (ch) =>
      ch.charCodeAt(0),
    );
    delete input["fabric.bin"];
    if (fabric.length !== 99944) throw Error("Missing Diretta circuit");
  }
  for (const [path, data] of Object.entries(input)) {
    const files = path.startsWith("sdk/") ? objects : headers;
    files[path] = Uint8Array.from(atob(data), (ch) => ch.charCodeAt(0));
  }
  // More objects for the linker, once a project needs them.
  const more = async (name) =>
    Object.fromEntries(
      Object.entries(JSON.parse(decode.decode(await read(name + ".json")))).map(
        ([path, data]) => [
          path,
          Uint8Array.from(atob(data), (ch) => ch.charCodeAt(0)),
        ],
      ),
    );
  return {
    more,
    rust: rustTools,
    compile,
    assemble,
    link,
    check,
    headers,
    objects,
    fabric,
    target,
    python,
  };
}

function validate(tools, elf, ram, imported, pioc) {
  const { check, python, rust } = tools;
  const diretta = tools.target === "diretta";
  if (elf.length > 2097152) throw Error("ELF exceeds the checker input limit");
  const api = new WebAssembly.Instance(check).exports;
  new Uint8Array(api.memory.buffer, api.ELF.value, elf.length).set(elf);

  const output = (len) =>
    new Uint8Array(api.memory.buffer, api.OUTPUT.value, Math.abs(len));
  // Physical layout identifiers match web/compiler/src/lib.rs.
  let message;
  if (!python) {
    let profile = ram ? 2 : diretta ? 1 : 0;
    if (rust?.embassy) profile = diretta ? 5 : 4;
    if (rust?.ram) profile = 6;
    if (rust?.flash) profile = 7;
    if (pioc) profile = 8;
    const size = api.check(elf.length, profile);
    if (size > 0) return { image: output(size).slice() };
    message = decode.decode(output(size)) || "Empty image";
  }
  if (python || (imported && diretta && !ram && !rust)) {
    const count = api.check(elf.length, 3);
    if (count === 36 * 1024 + 99944) {
      const bytes = output(count);
      return { image: bytes.slice(0, 36 * 1024), vm: bytes.slice(36 * 1024) };
    }
    if (python)
      throw Error(
        count < 0 ? decode.decode(output(count)) : "Invalid MicroPython slots",
      );
  }
  throw Error(message);
}

const flags = [
  "-quiet",
  "-mcmodel=medany",
  "-Os",
  "-ffunction-sections",
  "-fdata-sections",
  "-ffreestanding",
  "-fno-exceptions",
  "-fno-rtti",
  "-fno-threadsafe-statics",
  "-fno-use-cxa-atexit",
  "-std=c++17",
  "-nostdinc",
  "-Icore",
  "-Ilib",
  "-Isrc",
  "-isystem",
  "include/gcc",
  "-isystem",
  "include",
  "-include",
  "core/weird_board.h",
  "-include",
  "core/Arduino.h",
  "-DARDUINO=10819",
];

// Emit MicroPython's upstream frozen-string tables. Assembly contains only
// integer byte values. No Python text is interpolated into assembler syntax.
function frozen(files) {
  const names = Object.keys(files).sort();
  if (!names.includes("src/main.py") || names.length > 64)
    throw Error("Expected src/main.py and up to 63 modules");
  const enc = new TextEncoder();
  const labels = [],
    sizes = [],
    content = [];
  for (const path of names) {
    if (
      !/^src\/[A-Za-z_][A-Za-z_0-9]*\.py$/.test(path) ||
      typeof files[path] !== "string" ||
      files[path].includes("\0")
    )
      throw Error("Expected a Python module in src/: " + path);
    // Zero terminates the size table, so represent empty modules with a newline.
    const data = enc.encode(files[path] || "\n");
    if (content.length + data.length > 36864)
      throw Error("Frozen modules exceed the application slot.");
    labels.push(...enc.encode(path.slice(4)), 0);
    sizes.push(data.length);
    content.push(...data, 0);
  }
  function table(label, values, kind = "byte") {
    let result =
      ".balign 4\n.global mp_frozen_" + label + "\nmp_frozen_" + label + ":\n";
    for (let i = 0; i < values.length; i += 64)
      result += "." + kind + " " + values.slice(i, i + 64).join(",") + "\n";
    return result;
  }
  return (
    '.section .rodata.frozen,"a"\n' +
    table("names", [...labels, 0]) +
    table("str_sizes", [...sizes, 0], "word") +
    table("str_content", [...content, 0]) +
    table("mpy_content", [0], "word")
  );
}

function assembleBoard(tools, text, log) {
  return tools.assemble(
    ["-march=rv32imac", "-mabi=ilp32", "-o", "board.o", "board.s"],
    { "board.s": text },
    "board.o",
    log,
  );
}

/** The circuit in the program's first slot, which the runtime loads at startup. */
function packedCircuit(tools, fabric, log) {
  const api = new WebAssembly.Instance(tools.check).exports;
  new Uint8Array(api.memory.buffer, api.ELF.value, fabric.length).set(fabric);
  const size = api.pack(fabric.length);
  if (!size) throw Error("Could not pack the circuit.");
  const bytes = new Uint8Array(api.memory.buffer, api.OUTPUT.value, size);
  log("Packed the circuit into " + size.toLocaleString("en-US") + " bytes");
  let text =
    '.section .rodata.weird_circuit,"a"\n.globl weird_circuit,weird_circuit_bytes\n' +
    ".set weird_circuit_bytes," +
    size +
    "\nweird_circuit:\n";
  for (let i = 0; i < size; i += 64)
    text += ".byte " + bytes.subarray(i, i + 64).join(",") + "\n";
  return text;
}

async function freeze(tools, files, log, settings) {
  const { assembly, links, linker, fabric = tools.fabric } = settings;
  const start = performance.now();
  const board = await assembleBoard(
    tools,
    assembly + packedCircuit(tools, fabric, log),
    log,
  );
  log(
    "Freezing Python sources for Diretta. The board compiles them on startup.",
  );
  const obj = await tools.assemble(
    ["-march=rv32imac", "-mabi=ilp32", "-o", "frozen.o", "frozen.s"],
    { "frozen.s": frozen(files) },
    "frozen.o",
    log,
  );
  let full = false;
  const read = (line) => {
    full ||= /will not fit in region|overflowed by/.test(line);
    log(line);
  };
  // Shorten RISC-V calls as in the native VM link to fit the second slot.
  const elf = await tools
    .link(
      [
        "--gc-sections",
        "--relax",
        "-Lsdk",
        "-T",
        "sdk/link.x",
        "-o",
        "app.elf",
        // The drivers of the machine module that this circuit needs.
        ...links.flatMap((link) => [
          "-u",
          link.split("=")[1],
          "--defsym=" + link,
        ]),
        "sdk/runtime.o",
        "--whole-archive",
        "sdk/core.a",
        "--no-whole-archive",
        "frozen.o",
        "board.o",
        "sdk/builtins.a",
      ],
      {
        ...tools.objects,
        "sdk/link.x": linker,
        "frozen.o": obj,
        "board.o": board,
      },
      "app.elf",
      read,
    )
    .catch((error) => {
      if (!full) throw error;
      throw Error(
        "The circuit, its drivers and the Python files don't fit together.",
      );
    });
  const result = await checked(tools, elf, log, start, false);
  if (!result.packed) throw Error("Expected both MicroPython slots");
  return result;
}

// Put functions of the HAL in the program, under the names that it calls. See
// `tool_symbols` in weird-board-config. Other builds drop them.
const link = (names) =>
  Object.entries(names).flatMap(([name, to]) => [
    "-u",
    to,
    `--defsym=${name}=${to}`,
  ]);
function toolSymbols(target, { debug, capture, live }) {
  if (target === "diretta")
    return debug
      ? link({
          __trap_entry: "weird_debug_entry",
          __debug_ready: "weird_debug_ready",
        })
      : [];
  const tools = Object.entries({ debug, capture, live }).filter(([, on]) => on);
  if (!tools.length) return [];
  // The first tool gets each request, and passes on what is not for it.
  let last = "usb";
  const names = { __usb_reply: "weird_tool_reply" };
  for (const [tool] of tools) {
    names[`__${last}_request`] = `weird_${tool}_request`;
    last = tool;
  }
  if (debug)
    Object.assign(names, {
      Exception: "weird_debug_entry",
      Breakpoint: "weird_debug_entry",
      __usb_ready: "weird_debug_ready",
      __debug_panic: "weird_debug_panic",
    });
  return link(names);
}

async function build(tools, files, log, settings) {
  const { board, assembly, clock, debug, pioc } = settings;
  const symbols = [
    ...(debug ? [] : ["-S"]),
    ...toolSymbols(tools.target, settings),
  ];
  if (tools.rust) {
    const start = performance.now();
    const elf = await compileRust(tools, files, log, board, symbols, debug);
    return checked(tools, elf, log, start, tools.rust.ram);
  }
  if (tools.python) return freeze(tools, files, log, settings);
  const started = performance.now();
  const diretta = tools.target === "diretta";
  const isa = diretta ? "rv32imac" : "rv32imc";
  const arch = ["-march=" + isa, "-mabi=ilp32"];
  const platform = diretta ? "-DARDUINO_ARCH_AG32" : "-DARDUINO_ARCH_CH32";

  const sources = Object.keys(files).sort();
  if (
    sources.length > 256 ||
    sources.filter((s) => s.startsWith("src/")).length > 64 ||
    !sources.includes("src/main.cpp")
  )
    throw Error("Expected src/main.cpp and up to 63 additional files");
  const libraries = new Set();
  for (const name of sources) {
    if (
      (!/^src\/(?:[a-zA-Z0-9_-]+\/){0,8}[a-zA-Z0-9_-]+\.(cpp|h|hpp|pioc\.h)$/.test(
        name,
      ) &&
        !/^libraries\/[a-zA-Z0-9_-]+\/src\/(?:[a-zA-Z0-9_-]+\/)*[a-zA-Z0-9_.-]+\.(cpp|h|hpp)$/.test(
          name,
        )) ||
      typeof files[name] !== "string"
    ) {
      throw Error("Unsupported source path: " + name);
    }
    if (name.startsWith("libraries/"))
      libraries.add("-I" + name.split("/").slice(0, 3).join("/"));
  }
  const objects = {};
  let headers = tools.headers;
  // The runtime with the PIOC's driver, which leaves the PIOC its memory.
  let runtime = {};
  if (pioc) {
    runtime = await (tools.pioc ??= tools.more("logica-pioc"));
    const path = "core/weird_board.h";
    headers = { ...headers, [path]: runtime[path] };
  }
  if (diretta) {
    objects["board.o"] = await assembleBoard(tools, assembly, log);
    const path = "core/weird_board.h";
    const text = decode.decode(headers[path]);
    headers = {
      ...headers,
      [path]: text.replace(/(#define F_CPU )\d+UL/, "$1" + clock + "UL"),
    };
  }
  for (const name of sources.filter((s) => s.endsWith(".cpp"))) {
    log("Compiling " + name);
    // The project's own code keeps every variable and the order of its lines.
    const level = debug && name.startsWith("src/") ? ["-O0", "-g"] : [];
    const asm = await tools.compile(
      [
        ...arch,
        ...flags,
        ...level,
        ...libraries,
        platform,
        "-o",
        "out.s",
        name,
      ],
      { ...headers, ...files },
      "out.s",
      log,
    );
    const object = await tools.assemble(
      [...arch, "-o", "out.o", "out.s"],
      { "out.s": asm },
      "out.o",
      log,
    );
    objects[name + ".o"] = object;
  }
  log(diretta ? "Linking Diretta · RV32IMAC" : "Linking Logica · RV32IMC");
  const elf = await tools.link(
    [
      "-m",
      "elf32lriscv",
      ...symbols,
      "--gc-sections",
      "--no-relax",
      "-Lsdk",
      ...(diretta
        ? []
        : [
            "-T",
            "sdk/memory.x",
            "-T",
            "sdk/weirdo.x",
            "-T",
            "sdk/weird-arduino.x",
          ]),
      "-T",
      "sdk/link.x",
      "-o",
      "app.elf",
      "sdk/runtime.o",
      "--whole-archive",
      "sdk/core.a",
      "--no-whole-archive",
      ...Object.keys(objects),
      "sdk/builtins.a",
    ],
    { ...tools.objects, ...runtime, ...objects },
    "app.elf",
    log,
  );
  return checked(tools, elf, log, started, false, false, pioc);
}

async function checked(
  tools,
  elf,
  log,
  started,
  ram,
  imported = false,
  pioc = false,
) {
  const diretta = tools.target === "diretta";
  if (ram && !diretta) throw Error("Logica cannot run images in RAM.");
  const { image, vm } = validate(tools, elf, ram, imported, pioc);
  // Copy the circuit for each result. Transferring a cached buffer detaches it.
  const fabric = vm ?? tools.fabric?.slice();
  if (vm) log("Checked both MicroPython slots");

  return {
    elf,
    image,
    target: tools.target,
    ram,
    packed: !!vm,
    fabric,
    fabricHash: fabric && (await digest(fabric)),
    sha256: await digest(image),
    ms: Math.round(performance.now() - started),
  };
}

let tools;
self.onmessage = async ({ data }) => {
  const log = (line) => self.postMessage({ type: "log", line });
  try {
    if (data.type === "prepare") {
      tools = await load(
        data.root,
        data.target,
        data.python,
        data.runtime,
        data.flash,
      );
      self.postMessage({ type: "ready" });
    } else if (data.type === "build" && tools) {
      const result = data.elf
        ? await checked(
            tools,
            data.elf,
            log,
            performance.now(),
            data.ram,
            true,
            data.pioc,
          )
        : await build(tools, data.files, log, data);
      self.postMessage({ type: "built", ...result }, [
        result.elf.buffer,
        result.image.buffer,
        ...(result.fabric ? [result.fabric.buffer] : []),
      ]);
    } else throw Error("Load the compiler before building");
  } catch (error) {
    self.postMessage({
      type: "error",
      message: String(error.message || error),
    });
  }
};
