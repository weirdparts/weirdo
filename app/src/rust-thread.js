// Each rustc thread has its own instance sharing LLVM's linear memory. The
// parent worker serializes WASI calls against one per-build memory filesystem.
self.onmessage = ({ data: { code, memory, signal, id, arg } }) => {
  function call(name, args) {
    Atomics.store(signal, 0, 0)
    self.postMessage({ name, args })
    Atomics.wait(signal, 0, 0)
    return signal[1]
  }
  try {
    const instance = new WebAssembly.Instance(code, {
      env: { memory },
      wasi_snapshot_preview1: new Proxy(
        {},
        {
          get:
            (_, name) =>
            (...args) =>
              call(name, args),
        },
      ),
      wasi: { 'thread-spawn': (arg) => call('spawn', [arg]) },
    })
    if (id === 0) instance.exports._start()
    else instance.exports.wasi_thread_start(id, arg)
    self.postMessage({ done: true })
  } catch (e) {
    self.postMessage({ error: e.message })
  }
}
