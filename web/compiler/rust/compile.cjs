// Packaging only. Build the matching sysroot with the same compiler as Chrome.
const { WASI } = require("node:wasi");
const { readFileSync } = require("node:fs");
const { Worker, workerData } = require("node:worker_threads");

const data = workerData || {
  code: new WebAssembly.Module(readFileSync("rustc.wasm")),
  memory: new WebAssembly.Memory({
    initial: 1024,
    maximum: 16384,
    shared: true,
  }),
  counter: new Int32Array(new SharedArrayBuffer(4)),
  args: ["rustc", "--sysroot", "/", ...process.argv.slice(2)],
};
const wasi = new WASI({
  version: "preview1",
  args: data.args,
  env: { RUSTC_BOOTSTRAP: "1" },
  preopens: { ".": ".", "/": "." },
  returnOnExit: true,
});
const instance = new WebAssembly.Instance(data.code, {
  env: { memory: data.memory },
  wasi_snapshot_preview1: wasi.wasiImport,
  wasi: {
    "thread-spawn"(arg) {
      const tid = Atomics.add(data.counter, 0, 1) + 1;
      if (tid > 16) return -1;
      new Worker(__filename, { workerData: { ...data, tid, arg } });
      return tid;
    },
  },
});
if (workerData) {
  wasi.initialize({ exports: { memory: data.memory } });
  instance.exports.wasi_thread_start(data.tid, data.arg);
} else process.exitCode = wasi.start(instance);
