import {
  ConsoleStdout,
  Directory,
  File,
  OpenFile,
  PreopenDirectory,
  WASI,
} from '@bjorn3/browser_wasi_shim'
import RustThread from './rust-thread.js?worker'

const encoder = new TextEncoder()
const decoder = new TextDecoder()

export async function loadRust(read, imac, embassy, flash) {
  if (!self.crossOriginIsolated || typeof SharedArrayBuffer === 'undefined')
    throw Error(
      'Rust builds require cross-origin isolation. Check the IDE server headers and reload.',
    )
  const arch = imac ? 'imac' : 'imc'
  async function unpack(name) {
    const stream = new Blob([await read(name + '.pack')])
      .stream()
      .pipeThrough(new DecompressionStream('gzip'))
    return new Uint8Array(await new Response(stream).arrayBuffer())
  }
  const [code, core, builtins] = await Promise.all([
    unpack('rustc').then(WebAssembly.compile),
    unpack(arch + '-core'),
    unpack(arch + '-compiler_builtins'),
  ])
  return {
    code,
    core,
    builtins,
    ram: imac && !flash,
    flash,
    embassy,
    triple: 'riscv32' + arch + '-unknown-none-elf',
  }
}

function expand(api, path, text, embassy, log) {
  const bytes = encoder.encode(text)
  if (bytes.length > 1048576) throw Error(path + ' exceeds 1 MiB')
  new Uint8Array(api.memory.buffer, api.ELF.value, bytes.length).set(bytes)
  const n = api.expand_rust(bytes.length, embassy, path === 'src/main.rs')
  const result = new Uint8Array(api.memory.buffer, api.ELF.value, Math.abs(n)).slice()
  if (n < 0) {
    log(path + ':' + decoder.decode(result))
    throw Error('Check the Rust source in Problems.')
  }
  return result
}

async function run(code, args, root, log) {
  const memory = new WebAssembly.Memory({ initial: 1024, maximum: 16384, shared: true })
  const stderr = ConsoleStdout.lineBuffered((line) =>
    log(line.replace(/: error\[E\d+\]: /, ': error: ')),
  )
  const wasi = new WASI(
    args,
    ['OUT_DIR=/out', 'RUSTC_BOOTSTRAP=1'],
    [
      new OpenFile(new File([])),
      stderr,
      stderr,
      new PreopenDirectory('.', root),
      new PreopenDirectory('/', root),
    ],
  )
  wasi.initialize({ exports: { memory } })
  const threads = []
  try {
    await new Promise((resolve, reject) => {
      function spawn(arg) {
        if (threads.length >= 16) return -1
        const worker = new RustThread()
        const id = threads.push(worker) - 1
        const signal = new Int32Array(new SharedArrayBuffer(8))
        worker.onerror = (e) => reject(Error(e.message || 'Rust compiler thread stopped'))
        worker.onmessage = ({ data }) => {
          if (data.done) {
            if (!id) resolve()
            return
          }
          if (data.error) return reject(Error('Rust compiler stopped: ' + data.error))
          const { name, args } = data
          if (name === 'proc_exit')
            return args[0] ? reject(Error('Rust compilation failed')) : resolve()
          try {
            signal[1] = name === 'spawn' ? spawn(args[0]) : wasi.wasiImport[name](...args)
            Atomics.store(signal, 0, 1)
            Atomics.notify(signal, 0)
          } catch (e) {
            reject(Error(name + ': ' + e.message))
          }
        }
        worker.postMessage({ code, memory, id, arg, signal })
        return id
      }
      spawn(0)
    })
  } finally {
    for (const worker of threads) worker.terminate()
  }
}

export async function compileRust(
  tools,
  files,
  log,
  board = 'pub use weird_hal::board::*;',
  symbols = undefined,
) {
  const { code, core, builtins, embassy, triple } = tools.rust
  const api = new WebAssembly.Instance(tools.check).exports
  const sources = Object.entries(files)
  if (!Object.hasOwn(files, 'src/main.rs') || sources.length > 64)
    throw Error('Expected src/main.rs and up to 63 modules')
  const src = new Map()
  for (const [path, text] of sources) {
    if (
      !/^src\/(?:[a-zA-Z_][a-zA-Z_0-9]*\/){0,8}[a-zA-Z_][a-zA-Z_0-9]*\.rs$/.test(path) ||
      typeof text !== 'string'
    )
      throw Error('Unsupported Rust source: ' + path)
    const parts = path.slice(4).split('/')
    const name = parts.pop()
    let folder = src
    for (const part of parts) {
      if (!folder.has(part)) folder.set(part, new Directory(new Map()))
      folder = folder.get(part).contents
    }
    folder.set(name, new File(expand(api, path, text, embassy, log)))
  }
  const bindings = tools.objects['sdk/libweird_hal.rlib']
  const lib = new Directory([
    ['libcore.rlib', new File(core, { readonly: true })],
    ['libcompiler_builtins.rlib', new File(builtins, { readonly: true })],
  ])
  const root = new Map([
    ['src', new Directory(src)],
    ['out', new Directory([['board.rs', new File(encoder.encode(board))]])],
    ['libweird_hal.rlib', new File(bindings, { readonly: true })],
    ['lib', new Directory([['rustlib', new Directory([[triple, new Directory([['lib', lib]])]])]])],
  ])
  log('Compiling src/main.rs · rustc 1.83.0-dev · ' + triple)
  const feature = tools.target === 'diretta' ? 'ag32vf303kcu6' : 'ch32x035g8u6'
  await run(
    code,
    [
      'rustc',
      '--sysroot',
      '/',
      '--target',
      triple,
      '--crate-name',
      'app',
      '-Zunstable-options',
      '--edition',
      '2024',
      '--emit=obj',
      '--error-format=short',
      '-Cpanic=abort',
      ...(symbols ? ['-Copt-level=0', '-Cdebug-assertions=off', '-g'] : ['-Copt-level=z']),
      '-Ccodegen-units=1',
      '-Zno-parallel-backend',
      '--cfg',
      'feature="' + feature + '"',
      '--cfg',
      'feature="default"',
      '--extern',
      'weird_hal=libweird_hal.rlib',
      ...(embassy ? ['--extern', 'embassy_executor=libweird_hal.rlib'] : []),
      'src/main.rs',
      '-o',
      'app.o',
    ],
    root,
    log,
  )
  const object = root.get('app.o')?.data
  if (!object?.length) throw Error('rustc produced no object file')
  log('Linking ' + (embassy ? 'Embassy' : 'Rust') + ' · ' + tools.target)
  const scripts = tools.target === 'chiare' ? ['-T', 'sdk/memory.x', '-T', 'sdk/weirdo.x'] : []
  return tools.link(
    [
      '-m',
      'elf32lriscv',
      ...(symbols ?? ['-S']),
      '--gc-sections',
      '--no-relax',
      '-Lsdk',
      ...scripts,
      '-T',
      'sdk/link.x',
      '-o',
      'app.elf',
      'sdk/runtime.o',
      'app.o',
      '--start-group',
      'sdk/libweird_hal.rlib',
      'core.a',
      'builtins.a',
      '--end-group',
    ],
    { ...tools.objects, 'app.o': object, 'core.a': core, 'builtins.a': builtins },
    'app.elf',
    log,
  )
}
