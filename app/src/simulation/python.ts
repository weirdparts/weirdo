import { File, type Directory } from '@bjorn3/browser_wasi_shim'
import type { loadPyodide, PyodideInterface } from 'pyodide'
import type { Python } from './icarus'

type Value = string | number | undefined

/** Files that `toolchains/cocotb` keeps out of its pack. */
export type Runner = { simulator: string; bench: string }

const latin = new TextDecoder('latin1')

/** Start Python, with cocotb. */
export async function startPython(
  load: typeof loadPyodide,
  indexURL: string,
  pack: Directory,
  { simulator, bench }: Runner,
) {
  const python = await load({ indexURL })
  const { FS } = python
  const put = (folder: Directory, path: string) => {
    FS.mkdirTree(path)
    for (const [name, entry] of folder.contents)
      if (entry instanceof File) FS.writeFile(path + '/' + name, entry.data)
      else put(entry as Directory, path + '/' + name)
  }
  put(pack, '/weirdo')
  FS.writeFile('/weirdo/site/cocotb/simulator.py', simulator)
  FS.writeFile('/weirdo/site/weirdo_bench.py', bench)
  python.runPython(`
import sys
path = ["/weirdo/site", *sys.path, "/weirdo/later"]
`)
  return python
}

// The interpreter stays for the next run, but nothing of the last one does.
const fresh = `
import os, shutil
again = "cocotb", "cocotb_tools", "pygpi", "weirdo_bench", "_weirdo"
for name, module in list(sys.modules.items()):
    file = getattr(module, "__file__", None) or ""
    if name.split(".")[0] in again or file.startswith("/project/"):
        del sys.modules[name]
sys.path[:] = path
os.chdir("/")
shutil.rmtree("/project", ignore_errors=True)
`

/** Run a testbench of the project on the module `top`. */
export function runPython(
  python: PyodideInterface,
  files: Record<string, string>,
  bench: string,
  top: string,
  print: (line: string) => void,
): Python {
  return (exports) => {
    const memory = exports.memory as WebAssembly.Memory
    const simulator = exports as Record<string, (...args: Value[]) => number>
    /** The simulator takes text with one byte for each character. */
    const write = (value: string) => {
      const at = simulator.malloc(value.length + 1)
      const bytes = new Uint8Array(memory.buffer, at, value.length + 1)
      for (let i = 0; i < value.length; i++) bytes[i] = value.charCodeAt(i)
      bytes[value.length] = 0
      return at
    }
    const call = (name: string, ...args: Value[]) => {
      const given = args.map((arg) => (typeof arg === 'string' ? write(arg) : (arg ?? 0)))
      const result = simulator[name](...given)
      args.forEach((arg, i) => typeof arg === 'string' && simulator.free(given[i]))
      return result
    }
    const text = (name: string, ...args: Value[]) => {
      const at = call(name, ...args)
      if (!at) return
      const bytes = new Uint8Array(memory.buffer)
      return latin.decode(bytes.subarray(at, bytes.indexOf(0, at)))
    }
    const { FS } = python
    python.runPython(fresh)
    python.registerJsModule('_weirdo', { call, text })
    python.setStdout({ batched: print })
    python.setStderr({ batched: print })
    for (const [path, data] of Object.entries(files)) {
      const file = '/project/' + path
      FS.mkdirTree(file.slice(0, file.lastIndexOf('/')))
      FS.writeFile(file, data)
    }
    FS.chdir('/project')
    const { run } = python.pyimport('weirdo_bench')
    const { _run } = python.pyimport('cocotb.simulator')
    return (callback) => {
      if (callback) return _run(callback)
      run(bench, top, 1)
      return 0
    }
  }
}
