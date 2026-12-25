import { gunzipSync } from 'fflate'
import { read, unpack } from '../fabric/wasi'
import { checkFiles } from '../verilog/check'
import library from '../../../crates/weird-agrv2k/data/synth/prims.v?raw'
import simulator from '../../../toolchains/cocotb/simulator.py?raw'
import bench from '../../../toolchains/cocotb/weirdo_bench.py?raw'
import { simulate, type Bench, type Tools } from './icarus'
import { runPython, startPython } from './python'
import { parse } from './vcd'
import { changed } from '../coverage/changed'

async function load(pack: ArrayBuffer): Promise<Tools> {
  const files = unpack(gunzipSync(new Uint8Array(pack)))
  const module = (name: string) =>
    WebAssembly.compile(read(files, name + '.wasm') as Uint8Array<ArrayBuffer>)
  const [ivlpp, ivl, vvp] = await Promise.all(['ivlpp', 'ivl', 'vvp'].map(module))
  return { ivlpp, ivl, vvp }
}

/** Python and cocotb, which download when a project first uses them. */
async function loadPython() {
  const folder = new URL('/python/', self.location.origin).href
  try {
    const { loadPyodide } = await import(/* @vite-ignore */ folder + 'pyodide.mjs')
    const response = await fetch(folder + 'cocotb.pack')
    if (!response.ok) throw Error(response.statusText)
    const pack = unpack(gunzipSync(new Uint8Array(await response.arrayBuffer())))
    return await startPython(loadPyodide, folder, pack, { simulator, bench })
  } catch {
    throw Error('Could not download Python. Check your connection, then try again.')
  }
}

const limit = 5000
let tools: Promise<Tools> | undefined
let python: ReturnType<typeof loadPython> | undefined
const checked = new Map()
type Request = { pack?: ArrayBuffer } & ({ bench: Bench } | { check: Bench['files'] })
self.onmessage = async ({ data }: MessageEvent<Request>) => {
  try {
    if (data.pack) tools = load(data.pack)
    if ('check' in data)
      return self.postMessage({ done: checkFiles(await tools!, data.check, checked, library) })
    let lines: string[] = []
    let count = 0
    let sent = performance.now()
    const send = () => {
      if (lines.length) self.postMessage({ log: lines })
      lines = []
      sent = performance.now()
    }
    const print = (line: string) => {
      if (++count === limit) line = `Hid the output after ${limit} lines.`
      if (count > limit) return
      lines.push(line)
      if (performance.now() - sent > 100) send()
    }
    const { files, top, python: path } = data.bench
    if (path && !python) {
      const first =
        import.meta.env.MODE === 'desktop' ? '' : '. The first use downloads about 8 MB.'
      print('Loading Python' + first)
      send()
      python = loadPython()
      python.catch(() => (python = undefined))
    }
    const interpreter = path && (await python!)
    const run = simulate(
      await tools!,
      data.bench,
      print,
      library,
      interpreter ? runPython(interpreter, files, path, top, print) : undefined,
    )
    send()
    const waves = run.waves && parse(run.waves)
    const covered = run.marks && { marks: run.marks, values: waves ? changed(waves) : [] }
    const { stopped, compiled } = run
    self.postMessage({ done: { stopped, waves, covered, compiled } })
  } catch (error) {
    self.postMessage({ error: error instanceof Error ? error.message : String(error) })
  }
}
