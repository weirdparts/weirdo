import { gunzipSync } from 'fflate'
import { read, unpack } from '../fabric/wasi'
import { checkFiles } from '../verilog/check'
import library from '../../../crates/weird-agrv2k/data/synth/prims.v?raw'
import { simulate, type Bench, type Tools } from './icarus'
import { parse } from './vcd'
import { changed } from '../coverage/changed'

async function load(pack: ArrayBuffer): Promise<Tools> {
  const files = unpack(gunzipSync(new Uint8Array(pack)))
  const module = (name: string) =>
    WebAssembly.compile(read(files, name + '.wasm') as Uint8Array<ArrayBuffer>)
  const [ivlpp, ivl, vvp] = await Promise.all(['ivlpp', 'ivl', 'vvp'].map(module))
  return { ivlpp, ivl, vvp }
}

const limit = 5000
let tools: Promise<Tools> | undefined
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
    const run = simulate(await tools!, data.bench, print, library)
    send()
    const waves = run.waves && parse(run.waves)
    const covered = run.marks && { marks: run.marks, values: waves ? changed(waves) : [] }
    const { stopped, compiled } = run
    self.postMessage({ done: { stopped, waves, covered, compiled } })
  } catch (error) {
    self.postMessage({ error: error instanceof Error ? error.message : String(error) })
  }
}
